#!/usr/bin/env python3
"""Control the running Bingux shell: Gnoblin plugin exports, Gnoblin's window objects and the session's audio and media."""

import argparse
import json
import math
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys

CAPTURE_REQUEST_ACTIONS = ("request", "result", "cancel-request")
CAPTURE_REQUEST_ID = re.compile(r"[A-Za-z0-9._-]{1,64}")
CAPTURE_OPTION_KEYS = ("fps", "delay", "quality", "audio", "format", "encoder", "cursor", "copy")
PANEL_ACTIONS = ("open", "close", "toggle", "status")
TIMEOUT = 10


class Failure(Exception):
    """A command that did not work: its message is printed on standard error and the exit status is 1."""


class Missing(Failure):
    """A command whose plugin export is not there: the plugin is off, or it has no export for the command yet."""


# The phases of a capture that is under way: a press of the shortcut stops or cancels them.
CAPTURE_BUSY = ("countdown", "starting", "recording", "finalizing")


def parser():
    result = argparse.ArgumentParser(prog="binguxctl", description=__doc__)
    result.add_argument(
        "--gnoblinctl",
        default=os.environ.get("BINGUX_GNOBLINCTL") or "gnoblinctl",
        help="gnoblinctl executable (default: BINGUX_GNOBLINCTL, else gnoblinctl on PATH)",
    )
    commands = result.add_subparsers(dest="command", required=True)
    commands.add_parser("status", help="Print shell state as JSON")
    commands.add_parser("reload", help="Reload the session configuration, and with it the shell's plugins")
    commands.add_parser("list", help="List every plugin export")
    capture = commands.add_parser("capture", help="Show, trigger or stop capture")
    capture.add_argument(
        "action",
        nargs="?",
        default="open",
        choices=[
            "open",
            "toggle",
            "take",
            "stop",
            "cancel",
            "status",
            "configure",
            "options",
            "request",
            "result",
            "cancel-request",
        ],
    )
    capture.add_argument("request_id", nargs="?", metavar="ID", help="Request ID for request, result or cancel-request")
    capture.add_argument("--mode", choices=["screenshot", "recording"], default="")
    capture.add_argument("--target", choices=["region", "screen", "window"], default="")
    capture.add_argument("--fps", type=int, choices=[15, 30, 60])
    capture.add_argument("--max-height", type=int, choices=[0, 720, 1080, 1440, 2160])
    capture.add_argument("--delay", type=int, choices=[0, 1, 2, 3, 5, 10])
    capture.add_argument("--quality", choices=["compact", "balanced", "high"])
    capture.add_argument("--audio", choices=["none", "system", "microphone", "both"])
    capture.add_argument("--format", choices=["png", "jpeg"])
    capture.add_argument("--encoder", choices=["auto", "cpu"])
    capture.add_argument("--output", help="Output directory")
    capture.add_argument("--cursor", action=argparse.BooleanOptionalAction, default=None)
    capture.add_argument("--copy", action=argparse.BooleanOptionalAction, default=None)
    capture.add_argument("--region", nargs=4, type=int, metavar=("X", "Y", "WIDTH", "HEIGHT"))
    request_mode = capture.add_mutually_exclusive_group()
    request_mode.add_argument("--interactive", action="store_true", help="Request: choose a region on screen")
    request_mode.add_argument("--desktop", action="store_true", help="Request: capture the whole desktop")
    audio = commands.add_parser("audio", help="Control default output volume or microphone gain")
    audio.add_argument(
        "action",
        nargs="?",
        default="status",
        choices=["status", "volume", "up", "down", "mute", "unmute", "toggle", "devices", "select"],
    )
    audio.add_argument("value", nargs="?", help="Percentage or device ID for select")
    audio.add_argument("--input", action="store_true", help="Control the default microphone")
    for name, actions in (
        ("network", ["status", "list", "refresh", "connect", "disconnect"]),
        ("vpn", ["status", "list", "connect", "disconnect"]),
        ("bluetooth", ["status", "list", "on", "off", "toggle", "scan", "connect", "disconnect"]),
        ("power", ["status", "set"]),
        ("night-light", ["status", "on", "off", "toggle"]),
        ("awake", ["status", "on", "off", "toggle"]),
    ):
        control = commands.add_parser(name, help=f"Control {name}")
        control.add_argument("action", nargs="?", default="status", choices=actions)
        control.add_argument("value", nargs="?")
    apps = commands.add_parser("apps", help="List or launch installed applications")
    apps.add_argument("action", nargs="?", default="list", choices=["list", "launch"])
    apps.add_argument("value", nargs="?", help="Search text for list, exact desktop ID for launch")
    apps.add_argument("--new-window", action="store_true", help="Request the app's new-window action")
    media = commands.add_parser("media", help="Control an MPRIS player")
    media.add_argument(
        "action",
        nargs="?",
        default="status",
        choices=["list", "status", "play", "pause", "toggle", "next", "previous", "seek"],
    )
    media.add_argument("value", nargs="?", type=float, help="Absolute position in seconds for seek")
    media.add_argument("--player", default="", help="Exact player ID from media list")
    for name, actions in (
        ("dock", ["list", "pin", "unpin", "move", "launch", "activate"]),
        ("windows", ["list", "activate", "minimize", "restore", "close", "menu"]),
    ):
        control = commands.add_parser(name, help=f"Control {name} by ID")
        control.add_argument("action", nargs="?", default="list", choices=actions)
        control.add_argument("id", nargs="?")
        if name == "dock":
            control.add_argument("position", nargs="?", type=int)
        if name == "windows":
            control.add_argument("x", nargs="?", type=float, help="menu: the global x of the point the menu opens at")
            control.add_argument("y", nargs="?", type=float, help="menu: the global y of the point the menu opens at")
    search = commands.add_parser("search", help="Control search or set its query")
    search.add_argument("action", nargs="?", default="open", choices=["open", "close", "toggle", "status", "query"])
    search.add_argument("text", nargs="*")
    for name in ("calendar", "controls", "metrics", "keyboard", "notifications"):
        command = commands.add_parser(name, help=f"Control {name}")
        actions = list(PANEL_ACTIONS)
        if name == "controls":
            actions += ["page", "list", "show", "hide"]
        if name == "keyboard":
            actions += ["next", "previous", "list", "select"]
        if name == "notifications":
            actions += ["list", "dismiss", "clear", "invoke"]
        command.add_argument("action", nargs="?", default="toggle", choices=actions)
        if name == "controls":
            command.add_argument("value", nargs="?", help="Page name or control ID")
            command.add_argument("--input", action="store_true", help="Open the audio input page")
        if name == "keyboard":
            command.add_argument("type", nargs="?", help="Source type from keyboard list")
            command.add_argument("id", nargs="?", help="Source ID from keyboard list")
        if name == "notifications":
            command.add_argument("id", nargs="?")
            command.add_argument("action_id", nargs="?")
    emoji = commands.add_parser("emoji", help="Control the emoji picker")
    emoji.add_argument("action", nargs="?", default="open", choices=["open", "close", "status"])
    dnd = commands.add_parser("dnd", help="Set Do Not Disturb")
    dnd.add_argument("action", nargs="?", default="status", choices=["on", "off", "toggle", "status"])
    sidebar = commands.add_parser("sidebar", help="Control the sidebar")
    sidebar.add_argument(
        "action",
        nargs="?",
        default="toggle",
        choices=["open", "close", "toggle", "popout", "dock", "select", "edge", "status"],
    )
    sidebar.add_argument("value", nargs="?")
    for name, actions in (("privacy", ["status"]), ("switcher", ["status", "close"])):
        command = commands.add_parser(name, help=f"Inspect {name}")
        command.add_argument("action", nargs="?", default="status", choices=actions)
    settings = commands.add_parser("settings", help="Open Bingux Settings, optionally at a panel")
    settings.add_argument(
        "address",
        nargs="?",
        default="",
        metavar="ADDRESS",
        help="Panel or address to open, for example sound, wifi/saved or bingux-settings://display/0",
    )
    identify = commands.add_parser("identify", help="Label each display with its number for a few seconds")
    identify_actions = identify.add_subparsers(dest="action", required=True)
    identify_show = identify_actions.add_parser("show", help="Label the named displays in the order given")
    identify_show.add_argument("connectors", nargs="+", metavar="CONNECTOR", help="Connector names, for example DP-1")
    identify_actions.add_parser("hide", help="Remove display labels now")
    ipc = commands.add_parser("ipc", help="Call a plugin export: TARGET METHOD ARGUMENT... calls TARGET::METHOD")
    ipc.add_argument("target")
    ipc.add_argument("method")
    ipc.add_argument("arguments", nargs=argparse.REMAINDER)
    return result


# -- the session ------------------------------------------------------------------------------------------------------------


def failure_message(done, from_gnoblinctl):
    """What a failed command said: `gnoblinctl --json` puts `{"error": {"message": ...}}` on standard output, its text form
    `gnoblinctl: code: message` on standard error."""
    try:
        message = json.loads(done.stdout)["error"]["message"]
    except (ValueError, KeyError, TypeError):
        message = (done.stderr or done.stdout).strip() or f"exit status {done.returncode}"
        if from_gnoblinctl:
            message = re.sub(r"^gnoblinctl: [\w-]+: ", "", message, count=1)
    return message


class Session:
    """The running Gnoblin session, spoken to through `gnoblinctl`."""

    def __init__(self, program, run=subprocess.run):
        self.program = program
        self.run = run
        self._exports = None

    def execute(self, argv, program=None):
        """The standard output of a command, or a Failure naming what it said."""
        try:
            done = self.run([program or self.program, *argv], capture_output=True, text=True, timeout=TIMEOUT)
        except FileNotFoundError as error:
            raise Failure(f"cannot run {program or self.program}: {error.strerror or error}") from None
        except subprocess.TimeoutExpired:
            raise Failure(f"{program or self.program} timed out; the command may still have run") from None
        if done.returncode:
            raise Failure(failure_message(done, program is None))
        return done.stdout

    def exports(self):
        """The names of every function the session's plugins export (`plugin list` prints them in each plugin's status)."""
        if self._exports is None:
            rows = json.loads(self.execute(["--json", "plugin", "list"]))
            if isinstance(rows, dict):
                rows = rows.get("plugins", [])
            found = set()
            for row in rows:
                if row.get("state") not in ("running", "degraded"):
                    continue
                for line in str(row.get("status", "")).splitlines():
                    if line.startswith("exports:"):
                        found.update(
                            word.strip().split(" ")[0] for word in line[len("exports:") :].split(",") if word.strip()
                        )
            self._exports = found
        return self._exports

    def has(self, name):
        return name in self.exports()

    def call(self, name, *arguments):
        """What the export `name` answers, as text. The arguments go as they are: `gnoblinctl plugin call` types a bare value
        (a number, `true`, else text) and reads no quotes, so an export that takes text reads any scalar as its characters."""
        if name not in self.exports():
            raise Missing(f"{name} is not exported: its plugin is not running or does not have it yet")
        words = [str(argument) for argument in arguments]
        output = self.execute(["--json", "plugin", "call", "--", name, *words])
        try:
            answer = json.loads(output)["answer"]
        except (ValueError, KeyError, TypeError):
            raise Failure(f"unexpected answer from {name}: {output.strip()}") from None
        return answer if isinstance(answer, str) else json.dumps(answer)

    def call_json(self, name, *arguments):
        text = self.call(name, *arguments)
        try:
            return json.loads(text)
        except ValueError:
            raise Failure(text) from None

    def call_ok(self, name, *arguments):
        """An export that answers `ok` when it worked, or says why it did not."""
        text = self.call(name, *arguments).strip()
        if text != "ok":
            raise Failure(text)


def say(value):
    print(value if isinstance(value, str) else json.dumps(value, separators=(",", ":")))


def refuse(message):
    return {"ok": False, "error": message}


# -- the panels -------------------------------------------------------------------------------------------------------------


def panel_status(session, name):
    """Whether the panel is open, as a bool."""
    if name == "search":
        return bool(session.call_json("search::status").get("open"))
    if name == "notifications":
        return bool(session.call_json("notifications::history", "status").get("open"))
    if name == "controls":
        return bool(session.call_json("controls::panel", "status").get("open"))
    return bool(session.call_json("top-bar::panel", name, "status").get("open"))


def panel_command(session, name, action):
    """`search`, `calendar`, `controls`, `metrics`, `keyboard` or `notifications` with open, close, toggle or status."""
    if action == "status":
        if name == "search":
            # The card's text as well as whether it is open, as the old status told it.
            return session.call_json("search::status")
        return {"open": panel_status(session, name)}
    want = (not panel_status(session, name)) if action == "toggle" else action == "open"
    if name == "search":
        session.call_ok("search::open" if want else "search::close")
    elif name == "notifications":
        session.call_json("notifications::history", "open" if want else "close")
    elif name == "controls":
        session.call_json("controls::panel", "open" if want else "close")
    else:
        answer = session.call_json("top-bar::panel", name, "open" if want else "close")
        if not answer.get("ok"):
            return answer
    return {"ok": True, "open": want}


# -- capture ----------------------------------------------------------------------------------------------------------------


def capture_options_given(args):
    return bool(
        args.target
        or args.max_height is not None
        or args.output is not None
        or args.region is not None
        or any(getattr(args, key) is not None for key in CAPTURE_OPTION_KEYS)
    )


def capture_options(args, cli):
    options = {key: getattr(args, key) for key in CAPTURE_OPTION_KEYS if getattr(args, key) is not None}
    if args.mode:
        options["kind"] = args.mode
    if args.target:
        options["target"] = args.target
    if args.max_height is not None:
        options["maxHeight"] = args.max_height
    if args.output is not None:
        options["directory"] = str(Path(args.output).expanduser().absolute())
    if args.region is not None:
        if min(args.region[:2]) < 0 or min(args.region[2:]) < 2:
            cli.error("Invalid capture region")
        options["region"] = dict(zip(("x", "y", "width", "height"), args.region))
    return options


def capture_command(session, args, cli):
    action = args.action
    if action in CAPTURE_REQUEST_ACTIONS:
        request_id = args.request_id or ""
        if not CAPTURE_REQUEST_ID.fullmatch(request_id):
            cli.error("capture request IDs are 1 to 64 letters, digits, dots, underscores or dashes")
        if action == "request":
            if args.interactive == args.desktop:
                cli.error("capture request needs exactly one of --interactive or --desktop")
            if args.mode not in ("", "screenshot"):
                cli.error("capture request takes screenshots only")
            if capture_options_given(args):
                cli.error("capture request takes no capture options")
            return session.call(
                "capture::request_desktop" if args.desktop else "capture::request_interactive", request_id
            )
        if args.interactive or args.desktop or args.mode or capture_options_given(args):
            cli.error("capture " + action + " takes only an ID")
        return session.call("capture::request_result" if action == "result" else "capture::request_cancel", request_id)
    if args.request_id is not None or args.interactive or args.desktop:
        cli.error("capture ID and request flags are only used with request, result or cancel-request")
    options = capture_options(args, cli)
    if action not in ("open", "configure") and options:
        cli.error("Capture options require open or configure")
    if action == "configure":
        if not options:
            cli.error("capture configure requires options; use capture options to inspect them")
        return session.call("capture::configure", json.dumps(options))
    if action == "open":
        extra = {key: value for key, value in options.items() if key not in ("kind", "target")}
        if extra:
            answer = session.call_json("capture::configure", json.dumps(options))
            if isinstance(answer, dict) and answer.get("error"):
                return refuse(answer["error"])
            return session.call("capture::open")
        if options:
            return session.call("capture::show", args.mode, args.target)
        return session.call("capture::open")
    if action == "status":
        return session.call("capture::status")
    if action == "options":
        return session.call("capture::options")
    if action == "stop":
        return session.call("capture::stop")
    if action == "cancel":
        state = session.call_json("capture::status")
        return session.call("capture::stop" if state.get("state") in CAPTURE_BUSY else "capture::close")
    if action == "toggle":
        # What the capture shortcut does: finish a recording, cancel a countdown, close the selector, or open it.
        state = session.call_json("capture::status")
        if state.get("state") in CAPTURE_BUSY:
            return session.call("capture::stop")
        if state.get("opened") or state.get("state") == "preparing":
            return session.call("capture::close")
        return session.call("capture::open")
    raise Missing("capture take is not available: the capture plugin has no export that presses Capture")


# -- notifications ----------------------------------------------------------------------------------------------------------


def notification_command(session, args, cli):
    action = args.action
    if action in ("list", "dismiss", "clear", "invoke"):
        if (action in ("dismiss", "invoke")) != (args.id is not None):
            cli.error("Notification ID required only for dismiss or invoke")
        if (action == "invoke") != (args.action_id is not None):
            cli.error("An action ID is required only for invoke")
    elif args.id is not None or args.action_id is not None:
        cli.error("This notification action takes no ID")
    if action == "list":
        return session.call("notifications::list")
    if action == "clear":
        session.call_json("notifications::clear")
        return {"ok": True}
    if action in ("dismiss", "invoke"):
        if not re.fullmatch(r"\d+", args.id):
            return refuse("Notification no longer exists")
        card = int(args.id)
        if action == "dismiss":
            answer = session.call("bingux.notifications.dismiss", card).strip()
        else:
            answer = session.call("bingux.notifications.invoke", card, args.action_id).strip()
        if answer == "ok":
            return {"ok": True}
        return refuse(
            "Notification no longer exists" if answer.startswith("no card") else "Notification action is unavailable"
        )
    return panel_command(session, "notifications", action)


# -- windows ----------------------------------------------------------------------------------------------------------------


def window_records(session):
    """The windows, by the compositor's id (what `gnoblinctl window` takes). The dock, when it runs, knows which are minimised,
    which `gnoblinctl window` does not say: its windows are matched by app id and title, and a window that has no single
    match has `minimized` null."""
    listing = json.loads(session.execute(["--json", "window", "list"]))
    known = session.call_json("dock::windows")["windows"] if session.has("dock::windows") else []
    records = []
    for item in listing.get("objects", []):
        properties = item.get("properties", item)
        app_id, title = properties.get("app_id", ""), properties.get("title", "")
        matches = [window for window in known if (window["appId"], window["title"]) == (app_id, title)]
        records.append(
            {
                "id": str(item.get("id")),
                "appId": app_id,
                "title": title,
                "active": bool(properties.get("focused", False)),
                "minimized": matches[0]["minimized"] if len(matches) == 1 else None,
            }
        )
    return records


def menu_window(session, window_id):
    """The id the window menu takes for the window `gnoblinctl window` calls `window_id`: the compositor's own id of the window, as
    the dock lists it, found by app id and title. `None` when the window is gone or has no single match."""
    record = next((record for record in window_records(session) if record["id"] == window_id), None)
    if record is None or not session.has("dock::windows"):
        return None
    known = session.call_json("dock::windows")["windows"]
    matches = [window for window in known if (window["appId"], window["title"]) == (record["appId"], record["title"])]
    return matches[0]["id"] if len(matches) == 1 else None


def window_command(session, args):
    records = window_records(session)
    if args.action == "list":
        return {"windows": records}
    if not any(record["id"] == args.id for record in records):
        return refuse("Window no longer exists; refresh the window list")
    if args.action == "activate":
        session.execute(["window", "call", args.id, "set_minimized", "value=false"])
        session.execute(["window", "call", args.id, "focus"])
    elif args.action == "minimize":
        session.execute(["window", "call", args.id, "set_minimized", "value=true"])
    elif args.action == "restore":
        session.execute(["window", "call", args.id, "set_minimized", "value=false"])
    else:
        session.execute(["window", "call", args.id, "close"])
    return {"ok": True}


# -- applications -----------------------------------------------------------------------------------------------------------


def desktop_directories():
    home = Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share")
    system = os.environ.get("XDG_DATA_DIRS") or "/usr/local/share:/usr/share"
    return [home / "applications", *(Path(part) / "applications" for part in system.split(":") if part)]


def read_desktop_entry(path):
    """The keys of a desktop file's `[Desktop Entry]` group."""
    values = {}
    inside = False
    try:
        lines = path.read_text(encoding="utf-8", errors="replace").splitlines()
    except OSError:
        return values
    for line in lines:
        line = line.strip()
        if line.startswith("["):
            inside = line == "[Desktop Entry]"
        elif inside and "=" in line and not line.startswith("#"):
            key, _, value = line.partition("=")
            values.setdefault(key.strip(), value.strip())
    return values


def installed_applications(directories=None, desktops=None):
    """The applications a menu shows: type Application, not hidden, with its program on the system, for this desktop. The
    first directory holding an id wins, as a user's own file shadows the system's."""
    current = set(
        filter(None, (desktops if desktops is not None else os.environ.get("XDG_CURRENT_DESKTOP", "")).split(":"))
    )
    found = {}
    for directory in directories if directories is not None else desktop_directories():
        if not directory.is_dir():
            continue
        for path in sorted(directory.rglob("*.desktop")):
            identity = "-".join(path.relative_to(directory).parts)
            if identity in found:
                continue
            found[identity] = read_desktop_entry(path)
    applications = []
    for identity, entry in found.items():
        if entry.get("Type") != "Application" or entry.get("Hidden") == "true" or entry.get("NoDisplay") == "true":
            continue
        only = set(filter(None, entry.get("OnlyShowIn", "").split(";")))
        not_in = set(filter(None, entry.get("NotShowIn", "").split(";")))
        if (only and not only & current) or (not_in & current):
            continue
        try_exec = entry.get("TryExec")
        if try_exec and not (shutil.which(try_exec) if "/" not in try_exec else os.access(try_exec, os.X_OK)):
            continue
        applications.append(
            {
                "id": identity,
                "name": entry.get("Name", identity),
                "genericName": entry.get("GenericName", ""),
                "icon": entry.get("Icon", ""),
                "terminal": entry.get("Terminal") == "true",
            }
        )
    return applications


def apps_command(session, args, cli):
    if args.new_window and args.action != "launch":
        cli.error("--new-window requires apps launch")
    applications = installed_applications()
    if args.action == "list":
        term = (args.value or "").strip().lower()
        shown = [
            {"id": app["id"], "name": app["name"], "icon": app["icon"], "terminal": app["terminal"]}
            for app in applications
            if not term or term in f"{app['id']} {app['name']} {app['genericName']}".lower()
        ]
        shown.sort(key=lambda app: (app["name"].lower(), app["id"]))
        return {"apps": shown}
    if not args.value:
        cli.error("apps launch requires a desktop ID from apps list")
    wanted = re.sub(r"\.desktop$", "", args.value)
    match = next((app for app in applications if re.sub(r"\.desktop$", "", app["id"]) == wanted), None)
    if match is None:
        return refuse("Installed application not found; use apps list")
    return session.call_json("dock::launch_app", match["id"], "true" if args.new_window else "false")


# -- audio ------------------------------------------------------------------------------------------------------------------


def tool(session, program, *argv):
    """The output of a program of the desktop's sound server (`wpctl`, `pw-dump`)."""
    return session.execute(list(argv), program=program)


def audio_target(args):
    return "@DEFAULT_AUDIO_SOURCE@" if args.input else "@DEFAULT_AUDIO_SINK@"


def audio_state(session, args):
    try:
        text = tool(session, "wpctl", "get-volume", audio_target(args))
    except Failure:
        raise Failure("Audio device is unavailable") from None
    found = re.match(r"Volume:\s*([0-9.]+)(\s*\[MUTED\])?", text.strip())
    if not found:
        raise Failure("Audio device is unavailable")
    return float(found.group(1)), bool(found.group(2))


def pipewire_nodes(session):
    """The sinks and sources of the sound server and which of each is the default: `(nodes, defaults)`."""
    dump = json.loads(tool(session, "pw-dump"))
    nodes, defaults = [], {}
    for item in dump:
        props = (item.get("info") or {}).get("props") or {}
        if item.get("type") == "PipeWire:Interface:Node" and props.get("media.class") in ("Audio/Sink", "Audio/Source"):
            nodes.append(
                {
                    "object": item["id"],
                    "name": props.get("node.name", ""),
                    "description": props.get("node.description")
                    or props.get("node.nick")
                    or props.get("node.name", ""),
                    "input": props["media.class"] == "Audio/Source",
                }
            )
        if (
            item.get("type") == "PipeWire:Interface:Metadata"
            and (item.get("props") or {}).get("metadata.name") == "default"
        ):
            for entry in item.get("metadata") or ():
                if entry.get("key") in ("default.audio.sink", "default.audio.source") and isinstance(
                    entry.get("value"), dict
                ):
                    defaults[entry["key"]] = entry["value"].get("name")
    return nodes, defaults


def audio_command(session, args, cli):
    action = args.action
    if action in ("devices", "select"):
        if (action == "select") != (args.value is not None):
            cli.error("A device ID is required only for audio select")
        nodes, defaults = pipewire_nodes(session)
        chosen = [node for node in nodes if node["input"] == args.input]
        default = defaults.get("default.audio.source" if args.input else "default.audio.sink")
        if action == "devices":
            return {
                "devices": [
                    {"id": node["name"], "name": node["description"], "selected": node["name"] == default}
                    for node in chosen
                ],
                "input": args.input,
            }
        node = next((node for node in chosen if node["name"] == args.value), None)
        if node is None:
            return refuse("Audio device no longer exists")
        tool(session, "wpctl", "set-default", str(node["object"]))
        return {"ok": True, "pending": True, "id": args.value}
    numeric = action in ("volume", "up", "down")
    if action == "volume" and args.value is None:
        cli.error("audio volume requires a percentage")
    if not numeric and args.value is not None:
        cli.error("This audio action takes no value")
    try:
        value = float(args.value) if args.value is not None else 5 if numeric else 0
    except ValueError:
        cli.error("Volume must be a number")
    if not math.isfinite(value) or not 0 <= value <= 100:
        cli.error("Volume must be between 0 and 100")
    volume, muted = audio_state(session, args)
    target = audio_target(args)
    if numeric:
        goal = value / 100 if action == "volume" else volume + (value if action == "up" else -value) / 100
        goal = max(0.0, min(1.0, goal))
        tool(session, "wpctl", "set-volume", target, f"{goal:.4f}")
    elif action != "status":
        tool(session, "wpctl", "set-mute", target, "toggle" if action == "toggle" else "1" if action == "mute" else "0")
    volume, muted = audio_state(session, args)
    return {"volume": round(volume * 100), "muted": muted, "input": args.input}


# -- media ------------------------------------------------------------------------------------------------------------------

MPRIS = "org.mpris.MediaPlayer2"
MPRIS_PATH = "/org/mpris/MediaPlayer2"
CAPABILITIES = {
    "play": "CanPlay",
    "pause": "CanPause",
    "next": "CanGoNext",
    "previous": "CanGoPrevious",
    "seek": "CanSeek",
}


def bus(session, *argv):
    """A call on the session bus: the JSON `busctl` prints, or None for a method that returns nothing."""
    text = tool(session, "busctl", "--user", "--json=short", *argv)
    return json.loads(text) if text.strip() else None


def player_properties(session, name, interface):
    reply = bus(session, "call", name, MPRIS_PATH, "org.freedesktop.DBus.Properties", "GetAll", "s", interface)
    return reply["data"][0]


def value_of(properties, key, default=None):
    entry = properties.get(key)
    return default if entry is None else entry["data"]


def media_players(session):
    names = bus(session, "call", "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "ListNames")[
        "data"
    ][0]
    players = []
    for name in sorted(name for name in names if name.startswith(MPRIS + ".")):
        try:
            player = player_properties(session, name, MPRIS + ".Player")
            root = player_properties(session, name, MPRIS)
        except (Failure, ValueError, KeyError, IndexError):
            continue
        metadata = value_of(player, "Metadata", {})
        artist = value_of(metadata, "xesam:artist", [])
        length = value_of(metadata, "mpris:length")
        position_supported = "Position" in player and bool(value_of(player, "CanSeek", False))
        players.append(
            {
                "bus": name,
                "properties": player,
                "trackId": value_of(metadata, "mpris:trackid", "/"),
                "record": {
                    "id": name,
                    "name": value_of(root, "Identity", name),
                    "playing": value_of(player, "PlaybackStatus", "") == "Playing",
                    "title": value_of(metadata, "xesam:title", ""),
                    "artist": ", ".join(artist) if isinstance(artist, list) else str(artist),
                    "position": value_of(player, "Position", 0) / 1e6 if position_supported else None,
                    "length": length / 1e6 if length is not None else None,
                },
            }
        )
    return players


def media_command(session, args, cli):
    action = args.action
    if action == "seek":
        if args.value is None or not math.isfinite(args.value) or args.value < 0:
            cli.error("media seek requires non-negative seconds")
    elif args.value is not None:
        cli.error("Only media seek accepts a position")
    players = media_players(session)
    if action == "list":
        return {"players": [player["record"] for player in players]}
    if args.player:
        player = next((candidate for candidate in players if candidate["bus"] == args.player), None)
    else:
        player = next(
            (candidate for candidate in players if candidate["record"]["playing"]), players[0] if players else None
        )
    if player is None:
        return refuse("Media player not found" if args.player else "No media player is available")
    if action == "status":
        return player["record"]
    properties = player["properties"]
    if not value_of(properties, "CanControl", False):
        return refuse("This player cannot be controlled")
    verb = ("pause" if player["record"]["playing"] else "play") if action == "toggle" else action
    if not value_of(properties, CAPABILITIES[verb], False):
        return refuse("This player does not support " + verb)
    target = [player["bus"], MPRIS_PATH, MPRIS + ".Player"]
    if verb == "seek":
        length = player["record"]["length"]
        if player["record"]["position"] is None or (length is not None and args.value > length):
            return refuse("Invalid playback position")
        bus(session, "call", *target, "SetPosition", "ox", player["trackId"], str(int(args.value * 1e6)))
    else:
        bus(session, "call", *target, verb.capitalize())
    return {"ok": True}


# -- the plugin session -----------------------------------------------------------------------------------------------------

NEEDS_EXPORT = {
    "network": "controls::network",
    "vpn": "controls::vpn",
    "bluetooth": "controls::bluetooth",
    "power": "controls::power",
    "night-light": "controls::night_light",
    "awake": "controls::awake",
}


def unavailable(command, export):
    return Missing(f"{command} is not available on the plugin session yet: no plugin exports {export}")


def keyboard_command(session, action, kind, identity):
    """`keyboard list`, `select TYPE ID`, `next` and `previous`, as the Quickshell shell answered them, on the bar's exports.

    `list` answers `{"ready","busy","error","sources":[{"type","id","name","selected"}]}`. `top-bar::keyboard-select` answers once the
    call is sent, so the bar has no selection under way to report: `busy` is always false and `error` null, and a choice the seat did
    not take shows as the layout still in use in the next `list`. `select`, `next` and `previous` answer `{"ok":true,"pending":true}`
    when the seat has been asked."""
    answer = session.call_json("top-bar::keyboard")
    current = answer.get("currentInputSource")
    sources = [
        {
            "type": source["type"],
            "id": source["id"],
            "name": source["displayName"],
            "selected": bool(current) and (source["type"], source["id"]) == (current["type"], current["id"]),
        }
        for source in answer.get("inputSources", [])
    ]
    ready = bool(answer.get("desktopStateAvailable"))
    if action == "list":
        return {"ready": ready, "busy": False, "error": None, "sources": sources}
    if not ready or not sources:
        return refuse("Keyboard controls are unavailable or busy")
    if action == "select":
        wanted = next((source for source in sources if (source["type"], source["id"]) == (kind, identity)), None)
        if wanted is None:
            return refuse("Keyboard source not found; use keyboard list")
    else:
        at = next((index for index, source in enumerate(sources) if source["selected"]), 0)
        wanted = sources[(at + (1 if action == "next" else -1)) % len(sources)]
    chosen = session.call_json("top-bar::keyboard-select", wanted["type"], wanted["id"])
    if chosen.get("ok") is not True:
        return refuse(str(chosen.get("error", "Keyboard controls are unavailable or busy")))
    return {"ok": True, "pending": True}


def shell_status(session):
    """Every panel's state, as the Quickshell shell's `status` told it: a plugin that is not running leaves its key null."""
    state = {}
    for key in ("search", "calendar", "controls", "metrics", "keyboard", "notifications"):
        try:
            state[key] = panel_status(session, key)
        except Missing:
            state[key] = None
    try:
        state["capture"] = session.call_json("capture::status").get("state")
    except Missing:
        state["capture"] = None
    try:
        state["sidebar"] = bool(session.call_json("sidebar::status").get("open"))
    except Missing:
        state["sidebar"] = None
    try:
        state["doNotDisturb"] = bool(session.call_json("notifications::dnd", "status").get("doNotDisturb"))
    except Missing:
        state["doNotDisturb"] = None
    return state


def run_command(session, args, cli):
    """Does the command and returns what it prints: a JSON value, a text, or None for a command that prints nothing."""
    command, action = args.command, getattr(args, "action", None)
    if command == "status":
        return shell_status(session)
    if command == "reload":
        session.execute(["config", "reload"])
        return None
    if command == "list":
        return {"exports": sorted(session.exports())}
    if command == "capture":
        return capture_command(session, args, cli)
    if command == "apps":
        return apps_command(session, args, cli)
    if command == "audio":
        return audio_command(session, args, cli)
    if command == "media":
        return media_command(session, args, cli)
    if command == "windows":
        if (action == "list") != (args.id is None):
            cli.error("An item ID is required for actions and omitted for list")
        if action == "menu":
            if args.x is None or args.y is None:
                cli.error("windows menu requires the window ID and the global X and Y of the point it opens at")
            window = menu_window(session, args.id)
            if window is None:
                return refuse("Window no longer exists, or the dock does not know it; refresh the window list")
            payload = {"menu_type": "wm", "window_id": window, "x": args.x, "y": args.y}
            return session.call_json("window-tools::menu", json.dumps(payload))
        if args.x is not None or args.y is not None:
            cli.error("Only windows menu takes a position")
        return window_command(session, args)
    if command == "dock":
        if (action == "list") != (args.id is None):
            cli.error("An item ID is required for actions and omitted for list")
        if action == "move" and (args.position is None or args.position < 0):
            cli.error("dock move requires a zero-based position")
        if action != "move" and args.position is not None:
            cli.error("Only dock move takes a position")
        if action == "list":
            return session.call("dock::list")
        return session.call_json("dock::" + action, *([args.id, args.position] if action == "move" else [args.id]))
    if command == "notifications":
        return notification_command(session, args, cli)
    if command in ("calendar", "metrics", "search", "controls", "keyboard") and action in PANEL_ACTIONS + ("query",):
        if command == "search" and action == "query":
            if not args.text:
                cli.error("search query requires text")
            session.call_ok("search::query", " ".join(args.text))
            return None
        if command == "search" and args.text:
            cli.error("query text requires search query")
        if command == "keyboard" and (args.type is not None or args.id is not None):
            cli.error("Only keyboard select takes a source type and ID")
        if command == "controls" and (args.value is not None or args.input):
            cli.error("This controls action takes no value")
        return panel_command(session, command, action)
    if command == "controls":
        needs_value = action in ("page", "show", "hide")
        if needs_value != (args.value is not None):
            cli.error("This controls action " + ("requires a value" if needs_value else "takes no value"))
        if args.input and (action != "page" or args.value != "audio"):
            cli.error("--input requires controls page audio")
        if action == "page":
            if args.value not in ("network", "bluetooth", "audio", "display", "vpn", "power", "customise"):
                cli.error("Unknown control-centre page")
            answer = session.call("controls::page", args.value, *(["--input"] if args.input else []))
            if answer.startswith("unknown page"):
                return refuse(answer)
            return {"ok": True, "page": args.value}
        raise unavailable("controls " + action, "controls::visibility")
    if command == "keyboard":
        if action == "select":
            if not (args.type and args.id):
                cli.error("keyboard select requires a source type and ID from keyboard list")
        elif args.type is not None or args.id is not None:
            cli.error("Only keyboard select takes a source type and ID")
        return keyboard_command(session, action, args.type, args.id)
    if command == "privacy":
        return session.call("top-bar::privacy")
    if command == "dnd":
        answer = session.call_json("notifications::dnd", action)
        if action == "status":
            return {"enabled": bool(answer.get("doNotDisturb"))}
        return {"ok": True, "requested": bool(answer.get("doNotDisturb"))}
    if command == "emoji":
        answer = session.call("emoji::" + action)
        return answer if action == "status" else None
    if command == "sidebar":
        allowed = {
            "edge": ["left", "top", "right"],
            "select": ["terminal", "notes", "monitor", "calendar", "media", "tasks"],
        }
        if action in allowed:
            if args.value not in allowed[action]:
                cli.error(f"sidebar {action} requires one of: {', '.join(allowed[action])}")
        elif args.value is not None:
            cli.error(f"sidebar {action} takes no argument")
        if action == "status":
            return session.call("sidebar::status")
        session.call_ok("sidebar::" + ("hide" if action == "close" else action), *([args.value] if args.value else []))
        return None
    if command == "switcher":
        if action == "status":
            return session.call("switcher::status")
        session.call("switcher::close")
        return None
    if command == "identify":
        if action == "hide":
            return session.call("window-tools::identify-hide")
        connectors = args.connectors
        if len(connectors) > 16:
            cli.error("identify takes at most 16 connectors")
        if len(set(connectors)) != len(connectors):
            cli.error("identify connectors must be unique")
        if not all(re.fullmatch(r"[A-Za-z0-9._-]{1,128}", connector) for connector in connectors):
            cli.error("identify connectors use letters, digits, dot, underscore and dash")
        return session.call("window-tools::identify", json.dumps(connectors))
    if command == "ipc":
        return ipc_command(session, args)
    if command in NEEDS_EXPORT:
        value = getattr(args, "value", None)
        needs_value = action in ("connect", "disconnect", "scan", "set")
        if needs_value != (value is not None):
            cli.error("This action " + ("requires a value" if needs_value else "takes no value"))
        if command == "bluetooth":
            if action == "scan" and value not in ("on", "off"):
                cli.error("bluetooth scan requires on or off")
            if action in ("connect", "disconnect") and not re.fullmatch(r"(?:[0-9a-fA-F]{2}:){5}[0-9a-fA-F]{2}", value):
                cli.error("Use a Bluetooth device address from bluetooth list")
        if (
            command == "network"
            and needs_value
            and not re.fullmatch(r"[0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}", value)
        ):
            cli.error("Use a saved connection UUID from network list")
        raise unavailable(f"{command} {action}", NEEDS_EXPORT[command])
    raise Failure(f"unknown command {command}")


# The Quickshell shell's IPC targets that callers still name with `binguxctl ipc`, the export each is now, and whether the
# answer is printed (a void method of the old shell printed nothing).
LEGACY_IPC = {
    ("introduction", "show"): ("window-tools::intro", ["show"], False),
    ("introduction", "dismiss"): ("window-tools::intro", ["dismiss"], False),
    ("introduction", "status"): ("window-tools::intro", ["status"], True),
    # The desktop portal's global-shortcuts provider: the approval of the shortcuts an application asks for.
    ("shortcuts", "requestShortcuts"): ("window-tools::shortcuts", ["request"], True),
    ("shortcuts", "requestResult"): ("window-tools::shortcuts", ["result"], True),
    ("shortcuts", "cancelRequest"): ("window-tools::shortcuts", ["cancel"], True),
    # The layout the session runs with, as the Quickshell shell's `shell layoutSnapshot` answered it.
    ("shell", "layoutSnapshot"): ("controls::layout-snapshot", [], True),
    # The window menu for a JSON request: menu_type, window_id, x, y and menu_context.
    ("shell", "windowMenu"): ("window-tools::menu", [], True),
}


def ipc_command(session, args):
    legacy = LEGACY_IPC.get((args.target, args.method))
    if legacy:
        name, fixed, prints = legacy
        answer = session.call(name, *fixed, *args.arguments)
        return answer if prints else None
    return session.call(f"{args.target}::{args.method}", *args.arguments)


SETTINGS_PANELS = (
    "appearance",
    "background",
    "desktop",
    "search",
    "display",
    "sound",
    "network",
    "wifi",
    "wi-fi",
    "wired",
    "ethernet",
    "vpn",
    "mobile",
    "wwan",
    "cellular",
    "proxy",
    "usage",
    "data-usage",
    "bluetooth",
    "power",
    "keyboard",
    "mouse",
    "datetime",
    "users",
    "applications",
    "accessibility",
    "about",
)


def settings_address_panel(address):
    """The sidebar panel an address names, or None when it names none.

    Accepts a bare address (`wifi/saved`) or a `bingux-settings://` address.
    """
    scheme, separator, rest = address.partition("://")
    if separator and scheme != "bingux-settings":
        return None
    if not separator:
        rest = address
    path = rest.split("#", 1)[0].split("?", 1)[0]
    segments = [segment for segment in path.split("/") if segment]
    if segments and segments[0] in SETTINGS_PANELS:
        return segments[0]
    return None


def open_settings(address, cli, spawn=subprocess.Popen):
    """Start the Settings application as its own session so it outlives binguxctl."""
    if address and settings_address_panel(address) is None:
        cli.error(
            "Unknown settings address; use a panel such as sound, or an address such as "
            "wifi/saved or bingux-settings://display/0. Panels: " + ", ".join(SETTINGS_PANELS)
        )
    executable = os.environ.get("BINGUX_SETTINGS_BIN", "bingux-settings")
    command = [executable, *([address] if address else [])]
    try:
        spawn(
            command,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
    except OSError as error:
        print(f"binguxctl: could not start {executable}: {error}", file=sys.stderr)
        return 1
    return 0


def main(argv=None, session=None):
    cli = parser()
    args = cli.parse_args(argv)
    if args.command == "settings":
        return open_settings(args.address, cli)
    session = session or Session(args.gnoblinctl)
    try:
        printed = run_command(session, args, cli)
    except Failure as error:
        print(f"binguxctl: {error}", file=sys.stderr)
        return 1
    except (OSError, ValueError, KeyError, IndexError) as error:
        print(f"binguxctl: {error}", file=sys.stderr)
        return 1
    if printed is not None:
        say(printed)
        if isinstance(printed, dict) and printed.get("ok") is False:
            return 1
        if isinstance(printed, str) and printed.lstrip().startswith("{"):
            try:
                reply = json.loads(printed)
            except ValueError:
                reply = None
            if isinstance(reply, dict) and (reply.get("ok") is False or ("error" in reply and "ok" not in reply)):
                return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
