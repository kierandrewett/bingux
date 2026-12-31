#!/usr/bin/env python3
"""Launch a desktop entry or one of its actions through GIO."""

import argparse
import json
import tempfile
from pathlib import Path
import sys
import os
import re
import signal
import time
import subprocess

TAG = "launch-application"

sys.path.insert(0, str(Path(__file__).resolve().parent))
from bingux_runtime import require_gi  # noqa: E402

require_gi(TAG, Gio="2.0", GioUnix="2.0", GLib="2.0")
from gi.repository import Gio, GioUnix, GLib  # noqa: E402 - require_gi selects the typelib versions first.

# pygobject 3.50 drops `self` from the methods of a desktop entry once GioUnix is imported ("TypeError: ... takes exactly 1
# argument (0 given)"), so a desktop entry's own methods are called through this class, which every version accepts.
DesktopAppInfo = GioUnix.DesktopAppInfo

FEEDBACK_PATH = None
LAST_ERROR = None
LAUNCH_ACCEPT_TIMEOUT = 5.0
# How long a D-Bus activatable application has to take its bus name once the session bus is asked to start it.
BUS_ACTIVATION_TIMEOUT = 15.0
HOST_MANAGER_TIMEOUT = 5.0
GRAPHICAL_ENVIRONMENT = ("DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY")


class LaunchTimeout(RuntimeError):
    pass


class LaunchContext(Gio.AppLaunchContext):
    def __init__(self, token):
        super().__init__()
        self.token = token or None
        # Shells and user managers are long-lived. Only the explicit per-gesture
        # token belongs to this launch; inherited startup state must not be reused.
        self.unsetenv("XDG_ACTIVATION_TOKEN")
        self.unsetenv("DESKTOP_STARTUP_ID")
        if self.token:
            self.setenv("XDG_ACTIVATION_TOKEN", self.token)

    def do_get_startup_notify_id(self, _info, _files):
        # GIO uses this for both Exec startup notification and D-Bus platform
        # data when the desktop entry opts in with StartupNotify=true.
        return self.token


def refresh_graphical_environment():
    """Use the current session display even when the caller started before it."""
    try:
        result = subprocess.run(
            ["systemctl", "--user", "show-environment"],
            capture_output=True,
            text=True,
            timeout=2,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired):
        return
    if result.returncode:
        return
    values = {}
    for line in result.stdout.splitlines():
        name, separator, value = line.partition("=")
        if separator and name in GRAPHICAL_ENVIRONMENT and value and "\0" not in value:
            values[name] = value
    os.environ.update(values)


def call_with_timeout(callback):
    """Bound a synchronous desktop launch so one broken app cannot wedge launchers."""

    def alarm(_signum, _frame):
        raise LaunchTimeout("The desktop entry did not respond while starting. It may be blocked by a full filesystem.")

    previous_handler = signal.getsignal(signal.SIGALRM)
    signal.signal(signal.SIGALRM, alarm)
    previous_timer = signal.setitimer(signal.ITIMER_REAL, LAUNCH_ACCEPT_TIMEOUT)
    try:
        return callback()
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)
        signal.signal(signal.SIGALRM, previous_handler)
        if previous_timer[0] > 0:
            signal.setitimer(signal.ITIMER_REAL, previous_timer[0], previous_timer[1])


def report_failure(name, message, notify):
    global LAST_ERROR
    LAST_ERROR = {"name": name, "message": message}
    print("BINGUX_LAUNCH_ERROR " + json.dumps(LAST_ERROR), flush=True)
    print(f"Could not launch {name}: {message}", file=sys.stderr, flush=True)
    if notify:
        try:
            bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
            bus.call_sync(
                "org.freedesktop.Notifications",
                "/org/freedesktop/Notifications",
                "org.freedesktop.Notifications",
                "Notify",
                GLib.Variant(
                    "(susssasa{sv}i)",
                    ("Bingux", 0, "dialog-error", f"Could not open {name}", message[:1000], [], {}, -1),
                ),
                None,
                Gio.DBusCallFlags.NONE,
                3000,
                None,
            )
        except GLib.Error as error:
            print(f"Launch error notification failed: {error.message}", file=sys.stderr)
    return 1


def bus_application(entry):
    """The session bus name GIO activates `entry` on, or None when GIO starts it from its `Exec` line.

    GIO's own rule (`app_id` in gdesktopappinfo.c): the entry says `DBusActivatable=true` and its file name, without `.desktop`,
    is a bus name.
    """
    filename = DesktopAppInfo.get_filename(entry)
    if not filename or not filename.endswith(".desktop") or not DesktopAppInfo.get_boolean(entry, "DBusActivatable"):
        return None
    name = os.path.basename(filename).removesuffix(".desktop")
    return name if Gio.dbus_is_name(name) and not name.startswith(":") else None


def start_bus_application(name):
    """Return once `name` has an owner on the session bus, starting the application through its service file if need be.

    GIO activates an application with `org.freedesktop.Application.Activate` (or `ActivateAction`) and does not wait for the
    reply: it queues the call, returns, and the launcher exits. A call to a name that nobody owns yet waits in the bus for
    the service to start, and the bus drops it when its sender has gone by then, so the application starts, is told nothing
    and quits again when it is idle. The reply to `StartServiceByName` comes when the name has an owner; a call GIO sends after
    that goes straight to the application, whether or not the launcher is still there.
    """
    try:
        bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
    except GLib.Error:
        return  # GIO finds no bus either and starts the application from its Exec line: there is nothing to wait for.

    def ask(method, signature, values, reply_signature=None):
        return bus.call_sync(
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            method,
            GLib.Variant(signature, values),
            GLib.VariantType(reply_signature) if reply_signature else None,
            Gio.DBusCallFlags.NONE,
            int(BUS_ACTIVATION_TIMEOUT * 1000),
            None,
        )

    try:
        # An application that is running owns its name whether or not a service file names it.
        if ask("NameHasOwner", "(s)", (name,), "(b)").unpack()[0]:
            return
        ask("StartServiceByName", "(su)", (name, 0))
    except GLib.Error as error:
        if error.matches(Gio.io_error_quark(), Gio.IOErrorEnum.TIMED_OUT):
            raise RuntimeError(
                f"The application did not take its name on the session bus within {BUS_ACTIVATION_TIMEOUT:g} seconds."
            ) from error
        # The bus's answer reads "GDBus.Error:org.freedesktop.DBus.Error.ServiceUnknown: The name ... was not provided ...".
        raise RuntimeError(re.sub(r"^GDBus\.Error:[\w.]+: ", "", error.message)) from error


def flush_session_bus():
    """Return once the calls GIO queued on the session bus are written to it: GIO's own flush is not waited for."""
    try:
        Gio.bus_get_sync(Gio.BusType.SESSION, None).flush_sync(None)
    except GLib.Error as error:
        raise RuntimeError(f"The application could not be told to open: {error.message}") from error


def launch_and_watch(entry, context):
    children = []
    accepted = call_with_timeout(
        lambda: DesktopAppInfo.launch_uris_as_manager_with_fds(
            entry,
            [],
            context,
            GLib.SpawnFlags.SEARCH_PATH | GLib.SpawnFlags.DO_NOT_REAP_CHILD,
            None,
            None,
            lambda _app, pid, _data: children.append(pid),
            None,
            -1,
            -1,
            -1,
        )
    )
    if not accepted:
        raise RuntimeError("Application launch was rejected")
    # Some launchers hand off to an existing instance and exit successfully.
    # Only a non-zero exit or signal is a confirmed failure.
    deadline = time.monotonic() + 4
    while children and time.monotonic() < deadline:
        for pid in children[:]:
            done, status = os.waitpid(pid, os.WNOHANG)
            if not done:
                continue
            children.remove(pid)
            code = os.waitstatus_to_exitcode(status)
            if code:
                reason = (
                    f"The application exited with code {code}."
                    if code > 0
                    else f"The application stopped with signal {-code}."
                )
                raise RuntimeError(reason + " Diagnostic output is in the user journal (bingux-app-launch).")
        if children:
            time.sleep(0.05)


def launch_local(args):
    refresh_graphical_environment()
    # This is a dedicated launcher process, not the shell or a shared worker.
    # Ordinary apps must not inherit a shell's negative nice. Preserve deliberate
    # positive nice and scheduler policy; later external rules can still override.
    try:
        if os.getpriority(os.PRIO_PROCESS, 0) < 0:
            os.setpriority(os.PRIO_PROCESS, 0, 0)
    except OSError as error:
        print(f"Could not reset inherited application priority: {error}", file=sys.stderr)
    identity = args.desktop_id
    # A launcher that is not installed (one on the desktop) is named by the absolute path of its file.
    from_file = identity.startswith("/") and identity.endswith(".desktop")
    if not identity or ("/" in identity and not from_file):
        raise ValueError("Expected a desktop entry ID or the path of a desktop file")
    steam_game = re.fullmatch(r"steam_app_([0-9]+)", identity)
    if steam_game:
        if args.action is not None:
            return report_failure(identity, "Steam shortcuts do not provide desktop actions.", args.notify_errors)
        if args.report_timeout:
            return report_failure(
                identity,
                "No application window appeared before the launch timeout. The application may still be starting or running in the background.",
                args.notify_errors,
            )
        uri = f"steam://rungameid/{steam_game.group(1)}"
        try:
            handler = Gio.AppInfo.get_default_for_uri_scheme("steam")
            if handler is None:
                return report_failure(identity, "Steam's URI handler is not installed.", args.notify_errors)
            accepted = handler.launch_uris([uri], LaunchContext(args.activation_token))
            if not accepted:
                return report_failure(identity, "Steam did not accept the launch request.", args.notify_errors)
        except GLib.Error as error:
            return report_failure(identity, error.message, args.notify_errors)
        return 0
    # Quickshell removes the file extension, including when the application
    # ID itself ends in .desktop (for example org.telegram.desktop).
    candidates = [identity] if from_file else [identity + ".desktop"]
    if identity.endswith(".desktop") and not from_file:
        candidates.insert(0, identity)
    entry = None
    for candidate in candidates:
        try:
            entry = DesktopAppInfo.new_from_filename(candidate) if from_file else DesktopAppInfo.new(candidate)
        except TypeError:
            continue
        if entry is not None:
            break
    if entry is None:
        directories = [GLib.get_user_data_dir(), *GLib.get_system_data_dirs()]
        exists = any(
            (Path(directory) / "applications" / candidate).is_file()
            for directory in directories
            for candidate in candidates
        )
        message = (
            "The desktop entry exists, but it is invalid or its executable is unavailable."
            if exists
            else "The installed desktop entry could not be found."
        )
        return report_failure(identity, message, args.notify_errors)
    if args.report_timeout:
        return report_failure(
            entry.get_display_name(),
            "No application window appeared before the launch timeout. The application may still be starting or running in the background.",
            True,
        )
    try:
        context = LaunchContext(args.activation_token)
        if args.action is not None and args.action not in DesktopAppInfo.list_actions(entry):
            return report_failure(
                entry.get_display_name(),
                f"The desktop action {args.action!r} is not available.",
                args.notify_errors,
            )
        application = bus_application(entry)
        if application:
            start_bus_application(application)
        if args.action is not None:
            call_with_timeout(lambda: DesktopAppInfo.launch_action(entry, args.action, context))
        elif args.new_window and "new-window" in DesktopAppInfo.list_actions(entry):
            call_with_timeout(lambda: DesktopAppInfo.launch_action(entry, "new-window", context))
        else:
            launch_and_watch(entry, context)
        if application:
            flush_session_bus()
    except (GLib.Error, RuntimeError) as error:
        return report_failure(entry.get_display_name(), str(error), args.notify_errors)
    return 0


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--feedback-file", help=argparse.SUPPRESS)
    parser.add_argument("--dock-feedback", action="store_true")
    parser.add_argument("--host-launch", action="store_true", help=argparse.SUPPRESS)
    parser.add_argument("--activation-token", help=argparse.SUPPRESS)
    parser.add_argument("--report-timeout", action="store_true")
    parser.add_argument("--notify-errors", action="store_true")
    action = parser.add_mutually_exclusive_group()
    action.add_argument("--new-window", action="store_true")
    action.add_argument("--action", help="Desktop action ID from the entry's Actions list (not its display name)")
    parser.add_argument("desktop_id")
    args = parser.parse_args(argv)
    os.environ.pop("XDG_ACTIVATION_TOKEN", None)
    os.environ.pop("DESKTOP_STARTUP_ID", None)
    global FEEDBACK_PATH
    FEEDBACK_PATH = args.feedback_file
    # A development runtime may use a private user namespace. Flatpak must
    # start from the host user manager, not inherit that nested namespace.
    if not args.host_launch and (args.notify_errors or args.dock_feedback):
        command = [
            "systemd-run",
            "--user",
            "--collect",
            "--quiet",
            "--property=ExitType=cgroup",
            "--property=SyslogIdentifier=bingux-app-launch",
            "--",
            sys.executable,
            os.path.realpath(__file__),
            "--host-launch",
            *(argv if argv is not None else sys.argv[1:]),
        ]
        if args.dock_feedback:
            # A private result file survives the host namespace boundary without
            # tying application stdout or lifetime to the shell's process pipes.
            with tempfile.TemporaryDirectory(
                prefix="bingux-launch-", dir=os.environ.get("XDG_RUNTIME_DIR")
            ) as directory:
                feedback = Path(directory) / "result.json"
                command[command.index("--host-launch") + 1 : command.index("--host-launch") + 1] = [
                    "--feedback-file",
                    str(feedback),
                ]
                try:
                    result = subprocess.run(command, capture_output=True, text=True, timeout=HOST_MANAGER_TIMEOUT)
                except subprocess.TimeoutExpired:
                    return report_failure(
                        args.desktop_id,
                        "The host application launcher did not respond. It may be blocked by a full filesystem.",
                        False,
                    )
                if result.returncode:
                    # If the user manager is still refusing transient units after
                    # space was reclaimed, launch in the current session. This
                    # keeps ordinary native apps usable without requiring logout.
                    return launch_local(args)
                deadline = time.monotonic() + 8
                while time.monotonic() < deadline:
                    if feedback.exists():
                        outcome = json.loads(feedback.read_text())
                        if outcome["error"]:
                            print("BINGUX_LAUNCH_ERROR " + json.dumps(outcome["error"]), flush=True)
                        return outcome["code"]
                    time.sleep(0.05)
                return report_failure(
                    args.desktop_id, "The application launcher did not respond. The app may still be starting.", False
                )
        try:
            result = subprocess.run(command, capture_output=True, text=True, timeout=HOST_MANAGER_TIMEOUT)
        except subprocess.TimeoutExpired:
            return report_failure(
                args.desktop_id,
                "The host application launcher did not respond. It may be blocked by a full filesystem.",
                args.notify_errors,
            )
        if result.returncode:
            return launch_local(args)
        return 0
    try:
        return launch_local(args)
    except ValueError as error:
        parser.error(str(error))


if __name__ == "__main__":
    code = main()
    if FEEDBACK_PATH:
        path = Path(FEEDBACK_PATH)
        try:
            temporary = path.with_suffix(".tmp")
            temporary.write_text(json.dumps({"code": code, "error": LAST_ERROR}))
            temporary.replace(path)
        except OSError as error:
            print(f"Could not return launch result: {error}", file=sys.stderr)
    raise SystemExit(code)
