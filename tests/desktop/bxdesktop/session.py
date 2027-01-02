"""`Session`: the isolated Gnoblin + Bingux desktop, started and torn down for a test run.

    with Session(stack, artefacts) as desktop:
        desktop.screenshot("boot")
        client = desktop.launch(["foot"])
        desktop.key("Return")

What starts, in order, inside one bubblewrap sandbox (`sandbox.py`):

1. a private `dbus-daemon` whose socket is in the session's runtime directory;
2. `gnoblin --config config.kdl` on its headless backend (`GNOBLIN_BACKEND=headless`): virtual outputs with no window and
   no hardware, whose pictures `grim` reads through `wlr-screencopy`. The compositor draws with the software renderer
   unless the config names another (`SessionConfig.renderer`). `config.kdl` is written by `kdl.py` from what the test
   asks for: the plugins that run, a plugin library's file, and nothing else. There is no `init.lua` and no Mutter.
3. what the config starts: for `desktop="quickshell"` the autostart entries the QML shell needs (the wallpaper, the shell
   and the popouts from `shell/bingux`); for `desktop="plugins"` the Gnoblin plugins of the test, which are the shell;
4. `bingux-statusd` (CPU/RAM, network, notifications), when it is built and the QML shell runs;
5. the input: `wtype` for keys (`zwp_virtual_keyboard_v1`) and a virtual pointer (`zwlr_virtual_pointer_v1`), both
   clients of the session's own socket (`wlinput.py`).

Commands are run inside the sandbox with `nsenter` (`run`, `spawn`), so a test
sees what a program in the session sees. Everything the session writes is in
`root` (a directory under `BINGUX_TEST_TMP`, else the system temporary directory), which `stop`
removes; logs and screenshots go to the artefact directory.
"""

from __future__ import annotations

import json
import os
import re
import shutil
import signal
import subprocess
import tempfile
import threading
import time
from dataclasses import dataclass, field, replace
from pathlib import Path

from . import frames, imaging, procguard, wlinput
from .kdl import Block, SessionConfig, native_plugin, shipped_switches
from .logs import Canary, LogReport, TurnVerdict, scan_logs
from .sandbox import SandboxSpec, bwrap_argv, nsenter_argv
from .stack import Stack

# The sockets Gnoblin makes in the runtime directory are `wayland-N`; the session finds the one that appears.
# A slow or busy machine (a CI runner, a developer machine under a build) needs longer waits, not
# different tests: BINGUX_TEST_TIMEOUT_SCALE=3 triples every `wait_until`.
TIMEOUT_SCALE = float(os.environ.get("BINGUX_TEST_TIMEOUT_SCALE", "1"))

# The variables of the run's own environment that reach every session in it.
RUN_VARIABLES = ("RUST_BACKTRACE", "GNOBLIN_LOG", "BINGUX_SHELL_TIMING", "BINGUX_SHELL_STALL_MS", "BINGUX_SHELL_PROBE")
# With `BINGUX_ANIM_PROBE=1` every process of a session logs each step of its animations to this file in the session's /tmp, which
# `_collect_logs` copies to the logs (`bingux_ui::motion`, `BINGUX_ANIM_LOG`).
ANIM_LOG = "bingux-anim.log"
RENDERERS = ("software", "gles", "vulkan")


def slowed_programs(setting: str | None = None) -> dict[str, str]:
    """The scripts for the programs `BINGUX_TEST_SLOW_PROGRAMS` (`name:milliseconds,...`) slows down.

    Each script waits and then runs the real program, as that program runs on a machine whose CPUs and disk are busy: a child
    process a callback of the plugin thread waits for takes that long, and the session's log shows the wait as time the callback
    was asleep. A name that is not installed is left out.
    """
    slowed: dict[str, str] = {}
    for item in (os.environ.get("BINGUX_TEST_SLOW_PROGRAMS", "") if setting is None else setting).split(","):
        name, _, milliseconds = item.strip().partition(":")
        real = shutil.which(name, path="/usr/local/bin:/usr/bin:/bin") if name else None
        if real and milliseconds.isdigit():
            slowed[name] = f'#!/bin/sh\nsleep {int(milliseconds) / 1000}\nexec {real} "$@"\n'
    return slowed


# How long `stop` lets the session end after asking (SIGTERM) before it kills what is left.
STOP_GRACE = 10.0
REST_POINTER = (1100, 450)

# Services of the real session that a test sandbox may activate on the bus.
# Anything else on the host's /usr/share/dbus-1/services (mail, calendar and
# contact servers, a sound server) stays unreachable.
DBUS_SERVICES = (
    "org.freedesktop.portal.Desktop",
    "org.freedesktop.impl.portal.PermissionStore",
    "org.freedesktop.impl.portal.desktop.gtk",
)


class SessionError(RuntimeError):
    pass


class CommandFailed(SessionError):
    """A command run in the session exited non-zero. The message carries its output."""

    def __init__(self, argv: list[str], done: subprocess.CompletedProcess):
        self.argv = argv
        self.returncode = done.returncode
        self.stdout = done.stdout
        self.stderr = done.stderr
        super().__init__(
            f"{' '.join(argv[:6])} exited with {done.returncode}\nstdout: {done.stdout.strip()[-800:]}\n"
            f"stderr: {done.stderr.strip()[-800:]}"
        )


def scratch_parent() -> Path:
    """Where a run's temporary root lives: BINGUX_TEST_TMP, else the system temporary directory (TMPDIR)."""
    configured = os.environ.get("BINGUX_TEST_TMP")
    for candidate in (configured, tempfile.gettempdir()):
        if candidate and Path(candidate).is_dir() and os.access(candidate, os.W_OK):
            return Path(candidate)
    raise SessionError("no writable directory for the session root; set BINGUX_TEST_TMP")


def sweep_stale_roots(parent: Path) -> list[Path]:
    """Remove session roots whose harness process is gone (it was killed before `stop` could run)."""
    removed = []
    for candidate in parent.glob("bingux-desktop-*"):
        try:
            owner = int((candidate / ".owner").read_text())
        except (OSError, ValueError):
            continue
        if not process_alive(owner):
            shutil.rmtree(candidate, ignore_errors=True)
            removed.append(candidate)
    return removed


def descendants(pid: int) -> set[int]:
    """Every live process below `pid`, read from /proc (host view)."""
    children: dict[int, list[int]] = {}
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        try:
            fields = (entry / "stat").read_text().rsplit(")", 1)[1].split()
            children.setdefault(int(fields[1]), []).append(int(entry.name))
        except (OSError, IndexError):
            continue
    found: set[int] = set()
    todo = [pid]
    while todo:
        for child in children.get(todo.pop(), []):
            if child not in found:
                found.add(child)
                todo.append(child)
    return found


def processes_in_namespace(pid_namespace: str | None) -> list[int]:
    """Host PIDs of every live process in a PID namespace, given as the text of /proc/PID/ns/pid."""
    if not pid_namespace:
        return []
    found = []
    for entry in Path("/proc").iterdir():
        if entry.name.isdigit():
            try:
                if os.readlink(entry / "ns" / "pid") == pid_namespace and process_alive(int(entry.name)):
                    found.append(int(entry.name))
            except OSError:
                continue
    return found


def process_alive(pid: int) -> bool:
    try:
        state = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()[0]
    except (OSError, IndexError):
        return False
    return state != "Z"


def namespace_pid(pid: int) -> int | None:
    """The PID a process has inside its own (innermost) PID namespace, from the last field of `NSpid` in /proc."""
    try:
        for line in Path(f"/proc/{pid}/status").read_text().splitlines():
            if line.startswith("NSpid:"):
                return int(line.split()[-1])
    except (OSError, ValueError):
        pass
    return None


def describe_process(pid: int) -> str:
    """`PID name: command line` of a process, read from /proc; what a teardown report says about it."""
    try:
        name = Path(f"/proc/{pid}/comm").read_text().strip()
        command = Path(f"/proc/{pid}/cmdline").read_bytes().replace(b"\0", b" ").decode(errors="replace").strip()
    except OSError:
        return f"{pid} (gone)"
    return f"{pid} {name}: {command[:120]}" if command else f"{pid} {name}"


def signal_processes(pids, sig: int) -> None:
    """Send `sig` to each process that still exists. A stopped process holds every signal but SIGKILL and SIGCONT pending."""
    for pid in pids:
        try:
            os.kill(pid, sig)
        except (ProcessLookupError, PermissionError):
            continue


def wake_and_terminate(pids) -> None:
    """Continue each process, then ask it to end: a stopped program takes SIGTERM only once it runs again."""
    pids = list(pids)
    signal_processes(pids, signal.SIGCONT)
    signal_processes(pids, signal.SIGTERM)


@dataclass
class Client:
    """A program started inside the session."""

    session: Session
    argv: list[str]
    process: subprocess.Popen
    log: Path
    window: dict | None = None
    service: bool = False  # started by the session itself (statusd), not by a test

    def host_tree(self) -> list[int]:
        """The `nsenter` that started the program, which is the process `self.process` is, and what is below it.

        The program is a child of `nsenter` as the host sees it. `nsenter` copies a stop of its child onto itself, so a
        client that is stopped (`kill -STOP`) leaves `nsenter` stopped too; its own SIGTERM stays pending. That stopped
        `nsenter` never reaps its dead child and keeps the session's PID namespace from ending.
        """
        if self.process.poll() is not None:
            return []
        return [self.process.pid, *sorted(descendants(self.process.pid))]

    def begin_end(self) -> list[int]:
        """Wake the program and everything it started, ask them to end, and return the processes asked."""
        tree = self.host_tree()
        wake_and_terminate(tree)
        return tree

    def finish_end(self, asked: list[int], deadline: float) -> dict[int, str]:
        """Wait until `deadline` (a `time.monotonic()` value) for the asked processes to end; kill what is left.

        Returns what had to be killed, by PID, each described. `self.process` is reaped either way.
        """
        while time.monotonic() < deadline:
            if self.process.poll() is not None and not any(process_alive(pid) for pid in asked):
                break
            time.sleep(0.05)
        survivors = [pid for pid in asked if process_alive(pid)]
        killed = {pid: describe_process(pid) for pid in survivors}
        signal_processes(survivors, signal.SIGKILL)
        try:
            self.process.wait(5)
        except subprocess.TimeoutExpired:  # unreachable for a process that has had SIGKILL; do not hang the teardown
            pass
        return killed

    def end(self, grace: float = 5.0) -> dict[int, str]:
        """Wake, ask to end, wait up to `grace` seconds, kill what is left. Returns what had to be killed."""
        asked = self.begin_end()
        return self.finish_end(asked, time.monotonic() + grace * TIMEOUT_SCALE)

    def close(self, timeout: float = 5.0) -> None:
        if self.window and self.session.alive:
            self.session.close_window(self.window)
        try:
            self.process.wait(timeout)
        except subprocess.TimeoutExpired:
            self.session.note_killed(self.end(3.0))


@dataclass
class Session:
    stack: Stack
    artefacts: Path
    name: str = "session"
    gpu: bool = False
    # "quickshell": the QML shell from this checkout, started by autostart; "plugins": what `config` runs is the desktop.
    desktop: str = "quickshell"
    # What `gnoblin` runs. The default is the compositor with its bundled plugins and, for the QML shell, its autostart.
    config: SessionConfig = field(default_factory=SessionConfig)
    services: tuple[str, ...] = ("bingux-statusd",)
    # PipeWire and WirePlumber with one null sink, started before the compositor as a login has them, for what follows the audio graph.
    audio: bool = False
    env: dict[str, str] = field(default_factory=dict)  # extra variables for everything in the session
    # Files to put in the session's home before anything starts, by path relative to it (`.config/bingux/bingux.toml`).
    home_files: dict[str, bytes | str] = field(default_factory=dict)
    # Programs to put first on the session's PATH (its `/tmp/bin`), by name, as the text of a shell script: a program a test slows
    # down, or replaces with one that records its calls.
    programs: dict[str, str] = field(default_factory=dict)
    # Shell lines run in the sandbox just before the compositor starts: a program the compositor's plugins expect to find already
    # running, as the greeter finds greetd.
    before_compositor: str = ""
    # Service files for the session bus (`dev.example.App.service`: the file name, the text), which the bus starts a program from
    # when a message goes to its name: an application that is D-Bus activatable. Their `Exec` runs with the bus's environment.
    dbus_services: dict[str, str] = field(default_factory=dict)

    root: Path = field(init=False)
    display: str = field(init=False, default="")  # the Wayland socket Gnoblin made, once it exists
    size: tuple[int, int, int, int] = field(init=False, default=(0, 0, 0, 0))  # the layout's x, y, width, height
    _bwrap: subprocess.Popen | None = field(init=False, default=None)
    _canary: subprocess.Popen | None = field(init=False, default=None)  # the stall canary, beside the compositor
    _inner_pid: int = field(init=False, default=0)
    _spawned: list[Client] = field(init=False, default_factory=list)
    _pointer: wlinput.VirtualPointer | None = field(init=False, default=None)
    _keyboard: wlinput.VirtualPointer | None = field(
        init=False, default=None
    )  # the same one-line protocol as the pointer
    _recorder: frames.FrameRecorder | None = field(init=False, default=None)
    _killed: dict[int, str] = field(init=False, default_factory=dict)
    _shots: int = field(init=False, default=0)
    started_at: float = field(init=False, default=0.0)
    namespaces: dict[str, str] = field(init=False, default_factory=dict)
    boot: dict = field(init=False, default_factory=dict)  # facts recorded when the desktop became ready
    # After `stop`: the processes that did not end when the session was asked to (they had to be killed, or survived the
    # kill), as PIDs and as one described line each. A test that leaks a process fails on these at teardown.
    leftover: list[int] = field(init=False, default_factory=list)
    leftover_report: list[str] = field(init=False, default_factory=list)

    # -- layout --------------------------------------------------------------

    @property
    def uid(self) -> int:
        return os.getuid()

    @property
    def runtime(self) -> str:
        return f"/run/user/{self.uid}"

    @property
    def home(self) -> str:
        return os.environ.get("HOME") or f"/home/{os.environ.get('USER', 'bingux')}"

    @property
    def alive(self) -> bool:
        return self._bwrap is not None and self._bwrap.poll() is None

    def sandbox_env(self) -> dict[str, str]:
        """The complete environment of every process in the session. Nothing is inherited."""
        stack = self.stack
        home = self.home
        bingux = stack.bingux_prefix
        data_dirs = [stack.gnoblin_prefix / "share"]
        if bingux:
            data_dirs.append(bingux / "share")
        data_dirs += [Path("/usr/local/share"), Path("/usr/share")]
        path = [str(stack.gnoblin_prefix / "bin"), "/tmp/bin"]
        if bingux:
            path.append(str(bingux / "bin"))
        path += ["/usr/local/bin", "/usr/bin"]
        env = {
            "HOME": home,
            "USER": os.environ.get("USER", "bingux"),
            "LANG": "C.UTF-8",
            "TZ": "UTC",
            "PATH": ":".join(path),
            "XDG_RUNTIME_DIR": self.runtime,
            "XDG_CONFIG_HOME": f"{home}/.config",
            "XDG_DATA_HOME": f"{home}/.local/share",
            "XDG_CACHE_HOME": f"{home}/.cache",
            "XDG_STATE_HOME": f"{home}/.local/state",
            "XDG_CONFIG_DIRS": "/etc/xdg",  # an empty tmpfs in the sandbox: no host autostart
            "XDG_DATA_DIRS": ":".join(str(d) for d in data_dirs),
            "XDG_CURRENT_DESKTOP": "Gnoblin",
            "XDG_SESSION_DESKTOP": "gnoblin",
            "XDG_SESSION_TYPE": "wayland",
            "DBUS_SESSION_BUS_ADDRESS": f"unix:path={self.runtime}/bus",
            "GSETTINGS_BACKEND": "keyfile",
            "GIO_USE_VFS": "local",
            "GVFS_DISABLE_FUSE": "1",
            "GTK_A11Y": "none",
            "NO_AT_BRIDGE": "1",
            "GDK_BACKEND": "wayland",
            "QT_QPA_PLATFORM": "wayland",
            "CLUTTER_BACKEND": "wayland",
            "GNOBLIN_BACKEND": "headless",
            "QT_LOGGING_RULES": "qt.qpa.services=false",
        }
        env.update({k: v for k, v in stack.gnoblin_env.items() if k != "XDG_DATA_DIRS"})
        if not self.gpu:
            env["LIBGL_ALWAYS_SOFTWARE"] = "1"
        if bingux:
            env.update(
                {
                    "QML_IMPORT_PATH": str(bingux / "lib" / "bingux" / "qml"),
                    "BINGUX_ADWAITA_ICON_DIR": str(bingux / "share" / "bingux" / "icons" / "Adwaita"),
                    "BINGUX_AUDIO_METER": str(bingux / "bin" / "bingux-audio-meter"),
                }
            )
        if stack.quickshell:
            env.update(
                {
                    "BINGUX_QUICKSHELL": str(stack.quickshell),
                    "BINGUX_CONFIG_PATH": str(stack.shell_dir),
                    "BINGUX_PYTHON": "/usr/bin/python3",
                }
            )
        for program, variable in (
            ("bingux-config", "BINGUX_CONFIG_BIN"),
            ("bingux-settings", "BINGUX_SETTINGS_BIN"),
            ("bingux-statusd", "BINGUX_STATUSD_BIN"),
        ):
            found = stack.binary(program)
            if found:
                env[variable] = str(found)
        # What a run asks of every session (a backtrace for a panic, the shell host's turn log: `docs/desktop-testing.md`, "The turn
        # budget"): the session inherits nothing else.
        env.update({name: os.environ[name] for name in RUN_VARIABLES if name in os.environ})
        # The shell host logs every turn that painted or took 0.3 ms (`shell-turn`) and starts its watchdog, which samples the plugin
        # thread while a callback runs, so that the log scan can tell a callback that waited from one the machine took time from. The
        # turn judge (`bxdesktop.logs.judge_turns`) needs the number of turns timed to know how many stalls the machine explains.
        env.setdefault("BINGUX_SHELL_TIMING", "1")
        if os.environ.get("BINGUX_ANIM_PROBE") == "1":
            env["BINGUX_ANIM_LOG"] = f"/tmp/{ANIM_LOG}"
        env.update(self.env)
        return env

    def client_env(self) -> dict[str, str]:
        env = self.sandbox_env()
        env["WAYLAND_DISPLAY"] = self.display
        return env

    # -- life cycle ----------------------------------------------------------

    def start(self, timeout: float = 90.0) -> Session:
        if self._bwrap is not None:
            raise SessionError("session already started")
        self.started_at = time.monotonic()
        self.artefacts.mkdir(parents=True, exist_ok=True)
        parent = scratch_parent()
        sweep_stale_roots(parent)
        self.root = Path(tempfile.mkdtemp(prefix="bingux-desktop-", dir=parent))
        (self.root / ".owner").write_text(str(os.getpid()))
        for sub in ("run", "tmp", "home", "logs", "tmp/bin"):
            (self.root / sub).mkdir(mode=0o700)
        # Xwayland makes its sockets here; the sandbox's /tmp is this directory, which starts empty.
        x11 = self.root / "tmp" / ".X11-unix"
        x11.mkdir()
        x11.chmod(0o1777)
        try:
            self._prepare()
            self._launch(timeout)
        except BaseException:
            self.stop()
            raise
        return self

    def _config(self, config: SessionConfig | None = None) -> SessionConfig:
        """The config of this run (`config`, else the one the test gave): what the test asked for, plus what its desktop needs.

        A desktop of plugins starts with the bundled Gnoblin plugins off that the installed session switches off
        (`kdl.shipped_switches`, read from `gnoblin/bingux.kdl`), so a test never runs a plugin the real session does not: a
        block of the test's own with the plugin's name turns it on. With `BINGUX_FRAME_PROBE=1` the session also loads the test
        plugin that logs each frame the compositor presents (`tests/desktop/plugins/frame-probe`). The QML shell gets its autostart.
        """
        config = config or self.config
        if self.desktop != "quickshell":
            config = replace(config, switched_off=shipped_switches())
            probe = (
                self.stack.shell_plugin("bingux-test-frame-probe")
                if os.environ.get("BINGUX_FRAME_PROBE") == "1"
                else None
            )
            if probe is not None:
                config = replace(config, plugins=(*config.plugins, native_plugin("frame-probe", probe)))
            return config
        # The autostart the Quickshell session had before its surfaces became plugins: the wallpaper first, so it can map while the shell starts.
        entries = (("bingux", "bingux --no-color"), ("bingux-popouts", "bingux-popouts"))
        autostart = Block(
            "autostart", children=tuple(Block(name, (("command", (command,)),)) for name, command in entries)
        )
        return replace(config, plugins=(autostart, *config.plugins))

    def config_text(self, config: SessionConfig | None = None) -> str:
        """The text of `config.kdl` this session writes for `config`, or for its own: what a test that rewrites the file
        (to turn a plugin off and reload) writes, so the reload keeps what the session started with."""
        return self._config(config).render()

    def _prepare(self) -> None:
        home = self.root / "home"
        config = home / ".config" / "gnoblin"
        config.mkdir(parents=True)
        (config / "config.kdl").write_text(self.config_text())
        for drop_in in self.config.drop_ins:
            (config / "conf.d").mkdir(exist_ok=True)
            (config / "conf.d" / drop_in.name).write_bytes(drop_in.read_bytes())
        for relative, content in self.home_files.items():
            target = home / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(content if isinstance(content, bytes) else content.encode())
        self._install_app_icons(home)
        # The commands the autostart names, as the packaged launchers run them.
        for command, entry in (
            ("bingux", ""),
            ("bingux-popouts", "/PopoutsShell.qml"),
        ):
            launcher = self.root / "tmp" / "bin" / command
            launcher.write_text(f'#!/bin/sh\nexec "$BINGUX_QUICKSHELL" -p "$BINGUX_CONFIG_PATH{entry}" "$@"\n')
            launcher.chmod(0o755)
        for name, script in {**slowed_programs(), **self.programs}.items():
            program = self.root / "tmp" / "bin" / name
            program.write_text(script)
            program.chmod(0o755)
        extra_services = self.root / "tmp" / "dbus-services"
        extra_services.mkdir()
        for name, text in self.dbus_services.items():
            (extra_services / name).write_text(text)
        services = self.root / "dbus-services"
        services.mkdir()
        host_services = Path("/usr/share/dbus-1/services")
        for service in DBUS_SERVICES:
            source = host_services / f"{service}.service"
            if source.is_file():
                shutil.copy2(source, services / source.name)
        (self.root / "tmp" / "dbus.conf").write_text(self._dbus_config(services))
        if self.audio:
            self._write_audio_config()
        (self.root / "tmp" / "init.sh").write_text(self._init_script())

    def _write_audio_config(self) -> None:
        """The config of the session's PipeWire (one null sink, `test-speakers`) and WirePlumber, under its `/tmp`."""
        tmp = self.root / "tmp"
        (tmp / "pwconf/pipewire.conf.d").mkdir(parents=True)
        (tmp / "wpconf/wireplumber/wireplumber.conf.d").mkdir(parents=True)
        for name in ("pipewire.conf", "client.conf"):
            source = Path("/usr/share/pipewire") / name
            if source.is_file():
                shutil.copy(source, tmp / "pwconf" / name)
        (tmp / "pwconf/pipewire.conf.d/90-test.conf").write_text(
            "context.objects = [\n"
            "  { factory = adapter args = { factory.name = support.null-audio-sink node.name = test-speakers"
            " media.class = Audio/Sink audio.position = [ FL FR ] object.linger = true } }\n]\n"
        )
        (tmp / "wpconf/wireplumber/wireplumber.conf.d/90-test.conf").write_text(
            "wireplumber.profiles = { main = { support.dbus = disabled monitor.alsa = disabled monitor.alsa-midi = disabled"
            " monitor.bluez = disabled monitor.libcamera = disabled monitor.v4l2 = disabled } }\n"
        )

    def _install_app_icons(self, home: Path) -> None:
        """The Bingux applications' icons, where `make install` puts them (`scripts/install-shell.py`): the hicolor theme's
        scalable apps. The sandbox has no prefix of the build, so they go to the user's icon directory, which every icon lookup
        searches first; the rows of search and the dock then show what a real session shows."""
        target = home / ".local" / "share" / "icons" / "hicolor" / "scalable" / "apps"
        target.mkdir(parents=True, exist_ok=True)
        for icon in sorted((self.stack.repo / "apps").glob("*/bingux-*.svg")):
            shutil.copy2(icon, target / icon.name)

    def _dbus_config(self, services: Path) -> str:
        gnoblin_services = self.stack.gnoblin_prefix / "share" / "dbus-1" / "services"
        extra = f"  <servicedir>{gnoblin_services}</servicedir>\n" if gnoblin_services.is_dir() else ""
        return (
            '<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"\n'
            ' "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">\n'
            "<busconfig>\n  <type>session</type>\n  <keep_umask/>\n"
            f"  <listen>unix:path={self.runtime}/bus</listen>\n"
            "  <auth>EXTERNAL</auth>\n"
            f"  <servicedir>{services}</servicedir>\n  <servicedir>/tmp/dbus-services</servicedir>\n{extra}"
            '  <policy context="default">\n    <allow send_destination="*" eavesdrop="true"/>\n'
            '    <allow eavesdrop="true"/>\n    <allow own="*"/>\n  </policy>\n'
            '  <limit name="max_incoming_unix_fds">250000000</limit>\n'
            '  <limit name="max_outgoing_unix_fds">250000000</limit>\n'
            '  <limit name="service_start_timeout">120000</limit>\n'
            "</busconfig>\n"
        )

    def _init_script(self) -> str:
        # The sandbox's first process. gnoblin is exec'd so that it, not a shell,
        # is the session leader: when it exits, the sandbox ends.
        return (
            "set -u\n"
            'mkdir -p "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_CACHE_HOME" "$XDG_STATE_HOME"\n'
            "dbus-daemon --config-file=/tmp/dbus.conf --nofork --print-address=1 >/logs/dbus.log 2>&1 &\n"
            f'for _ in $(seq 1 100); do [ -S "{self.runtime}/bus" ] && break; sleep 0.1; done\n'
            + (
                "PIPEWIRE_CONFIG_DIR=/tmp/pwconf pipewire >/logs/pipewire.log 2>&1 &\n"
                f'for _ in $(seq 1 100); do [ -S "{self.runtime}/pipewire-0" ] && break; sleep 0.1; done\n'
                "XDG_CONFIG_HOME=/tmp/wpconf wireplumber >/logs/wireplumber.log 2>&1 &\n"
                "for _ in $(seq 1 100); do pw-cli ls Node 2>/dev/null | grep -q test-speakers && break; sleep 0.1; done\n"
                "sleep 1\n"
                if self.audio
                else ""
            )
            + (self.before_compositor and self.before_compositor.rstrip("\n") + "\n")
            + "unset WAYLAND_DISPLAY DISPLAY\n"
            f'exec gnoblin --config "{self.home}/.config/gnoblin/config.kdl" >/logs/gnoblin.log 2>&1\n'
        )

    def _launch(self, timeout: float) -> None:
        stack = self.stack
        read_only = [stack.repo, stack.gnoblin_prefix]
        for optional in (
            stack.quickshell and stack.quickshell.parent,
            stack.bingux_prefix,
            stack.cargo_target,
            stack.shell_target,
        ):
            if optional:
                read_only.append(optional)
        # The host's fontconfig cache, which the package that installed the fonts made, as on any machine. Without it the first
        # program that asks for a font (`fc-list`, Skia's font manager) reads the header of every installed font file to make one,
        # which is 9 to 16 s with a large font set, and every program that asks meanwhile does the same: a session would spend its
        # first seconds on what no real session does.
        fontconfig_cache = Path("/var/cache/fontconfig")
        if fontconfig_cache.is_dir():
            read_only.append(fontconfig_cache)
        read_only = sorted({p.resolve() for p in read_only}, key=lambda p: len(p.parts))
        # Quickshell's directory is only needed when it lives outside /usr.
        read_only = [p for p in read_only if not str(p).startswith(("/usr/bin", "/usr/local/bin"))]
        pointer_program = wlinput.build_virtual_pointer(self.root / "tmp")
        keyboard_program = wlinput.build_virtual_keyboard(self.root / "tmp")
        canary_program = wlinput.build_stall_canary(self.root / "tmp")
        status_read, status_write = os.pipe()
        spec = SandboxSpec(
            root=self.root,
            uid=self.uid,
            home=self.home,
            env=self.sandbox_env(),
            read_only=tuple(read_only),
            dri=self.gpu,
            command=("bash", "/tmp/init.sh"),
            extra_args=("--json-status-fd", str(status_write)),
        )
        argv = bwrap_argv(spec, str(stack.tools["bwrap"]))
        (self.artefacts / "bwrap-command.txt").write_text(" \\\n  ".join(argv) + "\n")
        self._bwrap = procguard.popen(
            argv,
            stdin=subprocess.DEVNULL,
            stdout=(self.artefacts / "bwrap.log").open("wb"),
            stderr=subprocess.STDOUT,
            pass_fds=(status_write,),
            env={"PATH": "/usr/bin:/bin"},
        )
        os.close(status_write)
        self._start_canary(canary_program)
        with os.fdopen(status_read) as status:
            try:
                self._inner_pid = int(json.loads(status.readline())["child-pid"])
            except (ValueError, KeyError) as error:
                raise SessionError(f"bwrap did not report its child ({error}); see bwrap.log") from error
        # Known before anything can fail, so a start that fails part-way still finds its processes at `stop`.
        self.namespaces = {"pid": os.readlink(f"/proc/{self._inner_pid}/ns/pid")}
        self._wait_for(self._compositor_ready, timeout, "Gnoblin to answer on its control socket")
        self.size = self._layout()
        if self.desktop == "quickshell":
            self._wait_for(self._shell_ready, timeout, "the Bingux shell's bar and wallpaper")
            self._wait_for(lambda: bool(self.shell_ipc("shell", "status")), timeout, "the shell's IPC")
            for service in self.services:
                self._start_service(service)
        self._start_input(pointer_program, keyboard_program)
        self.namespaces = {
            kind: os.readlink(f"/proc/{self._inner_pid}/ns/{kind}") for kind in ("pid", "mnt", "net", "user")
        }

    def _wait_for(self, check, timeout: float, what: str) -> None:
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if self._bwrap is None or self._bwrap.poll() is not None:
                raise SessionError(f"the sandbox exited while waiting for {what}\n{self.tail('gnoblin.log')}")
            try:
                if check():
                    return
            except (OSError, SessionError, subprocess.SubprocessError, ValueError, KeyError):
                pass
            time.sleep(0.25)
        raise SessionError(f"timed out after {timeout:.0f}s waiting for {what}\n{self.tail('gnoblin.log')}")

    def _compositor_ready(self) -> bool:
        # Gnoblin's Wayland socket is `gnoblin-wayland.sock` in the runtime directory (its log says `listening socket=...`).
        socket = self.root / "run" / "gnoblin-wayland.sock"
        if not socket.exists():
            return False
        self.display = socket.name
        return "pong" in self.gnoblinctl("ping", check=False)

    def _layout(self) -> tuple[int, int, int, int]:
        """The bounding box of every output, in logical pixels: what an absolute pointer position is measured against."""
        ids = [o["id"] for o in self._gnoblin_json("output", "list").get("objects", [])]
        boxes = []
        for output in ids:
            x, y, w, h = (
                int(self.gnoblinctl("output", "get", str(output), key).strip()) for key in ("x", "y", "width", "height")
            )
            boxes.append((x, y, x + w, y + h))
        if not boxes:
            raise SessionError("Gnoblin reports no output")
        left, top = min(b[0] for b in boxes), min(b[1] for b in boxes)
        return (left, top, max(b[2] for b in boxes) - left, max(b[3] for b in boxes) - top)

    def _shell_ready(self) -> bool:
        # The QML shell's bar and wallpaper are layer-shell surfaces, which `gnoblinctl` of this Gnoblin does not list (see
        # docs/desktop-testing.md, "Gnoblin gaps"): the shell's own IPC answers once its panels exist.
        return bool(self.shell_ipc("shell", "status"))

    def _start_service(self, program: str) -> None:
        binary = self.stack.binary(program)
        if binary is None:
            return
        self.spawn([str(binary)], name=program).service = True

    def _start_canary(self, program: Path) -> None:
        """Start the stall canary beside the compositor, for as long as the session lives (`tests/lib/stall-canary.c`).

        It measures, on this machine in these minutes, how often a thread that is running is charged CPU time it did not use and how
        much, which the turn judge needs to tell the machine's stalls from slow turns (`bxdesktop.logs.judge_turns`). It runs at the
        priority of the harness, which is the compositor's too, with four threads of 2 ms bursts and two of 0.5 ms, one burst of each thread about every 100 ms: about 9% of one CPU on an
        idle machine, a load the canary adds to the machine it measures. It leads its own process
        group and asks the kernel to kill it when the harness dies (`procguard.popen`), and `stop` ends it.
        """
        with (self.root / "logs" / "canary.log").open("wb") as log:
            self._canary = procguard.popen(
                [str(program)],
                stdin=subprocess.DEVNULL,
                stdout=log,
                stderr=subprocess.STDOUT,
                env={"PATH": "/usr/bin:/bin"},
            )

    def _start_input(self, pointer_program: Path, keyboard_program: Path) -> None:

        def start() -> subprocess.Popen:
            _, _, width, height = self.size  # read when the pointer starts, so a changed layout is followed
            return procguard.popen(
                self._nsenter(["/tmp/" + pointer_program.name, str(width), str(height)]),
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=(self.artefacts / "virtual-pointer.log").open("ab"),
                env=self.client_env(),
                text=True,
                own_group=False,
            )

        self._pointer = wlinput.VirtualPointer(start)
        self._keyboard = wlinput.VirtualPointer(
            lambda: procguard.popen(
                self._nsenter(["/tmp/" + keyboard_program.name]),
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=(self.artefacts / "virtual-keyboard.log").open("ab"),
                env=self.client_env(),
                text=True,
                own_group=False,
            )
        )
        self._keyboard.send("tap Shift_L")  # the keyboard is new to the seat, as the pointer's first motion is
        # The virtual keyboard of the first wtype is new to the seat; a first Shift tap makes it known without a visible effect.
        self.run(["wtype", "-k", "Shift_L"], check=False)

    def relayout(self) -> None:
        """Read the outputs again after a mode or scale change, and make the virtual pointer measure against the new layout."""
        self.size = self._layout()
        if self._pointer is not None:
            self._pointer.close()
        if self._recorder is not None:
            self._recorder.close()

    def note_killed(self, killed: dict[int, str]) -> None:
        """Remember processes the harness had to kill, so `stop` reports them as left behind."""
        self._killed.update(killed)

    def _namespace_pids(self) -> list[int]:
        """Host PIDs of the live processes in the session's PID namespace, except its init (bwrap's reaper)."""
        return [pid for pid in processes_in_namespace(self.namespaces.get("pid")) if pid != self._inner_pid]

    def stop(self, read: tuple[str, ...] = ()) -> dict[str, str | None]:
        """End everything in the session, collect its logs, remove its root. Safe to call twice.

        Ending is ordered, and every wait has a deadline of `STOP_GRACE` seconds:

        1. Continue every process in the session's PID namespace (a stopped program holds SIGTERM pending), then ask to
           end, with SIGTERM, each program a test started: the clients `spawn` made, with what they started, and
           whatever else is not below the compositor. The compositor is the session's first process, the init script
           that became `gnoblin`; the dbus daemon, Xwayland and the shell plugins are below it.
        2. Ask the compositor and what is below it to end. The sandbox's init exits when every process below it has.
        3. After each wait, SIGKILL what is left, and reap the `nsenter` processes that spawned the clients.

        What step 3 had to kill did not end when asked. It is a process a test left behind, and `leftover` and
        `leftover_report` hold it; the fixtures fail the test on them through `assert_ended`. The session is gone
        either way, and a stopped client does not keep its PID namespace alive.

        `read` names files of the session's root (`home/.config/bingux/sidebar-notes.ini`): they are read once everything in it has
        ended, the compositor's exit included, and returned by name (`None` for a file that is not there), since `stop` removes the
        root. It is how a test asks what the end of the session left on disk.
        """
        if getattr(self, "root", None) is None:
            return {}
        if self._pointer is not None:
            self._pointer.close()
            self._pointer = None
        if self._keyboard is not None:
            self._keyboard.close()
            self._keyboard = None
        if self._recorder is not None:
            self._recorder.close()
            self._recorder = None
        killed: dict[int, str] = dict(self._killed)

        def kill(pids) -> None:
            """SIGKILL processes that are still alive, remembering what each was (the first description is kept)."""
            alive = [pid for pid in pids if process_alive(pid)]
            for pid in alive:
                killed.setdefault(pid, describe_process(pid))
            signal_processes(alive, signal.SIGKILL)

        def wait_for_exit(pids, grace: float) -> None:
            deadline = time.monotonic() + grace * TIMEOUT_SCALE
            while any(process_alive(pid) for pid in pids) and time.monotonic() < deadline:
                time.sleep(0.05)

        bwrap = self._bwrap
        snapshot = descendants(bwrap.pid) if bwrap else set()
        asked = [(client, client.begin_end()) for client in self._spawned]
        if bwrap is not None and bwrap.poll() is None:
            inside_ns = self._namespace_pids()
            signal_processes(inside_ns, signal.SIGCONT)
            leader = next((pid for pid in inside_ns if namespace_pid(pid) == 2), None)
            session_tree = {leader, *descendants(leader)} if leader else set()
            outside = [pid for pid in inside_ns if pid not in session_tree]
            clients = [pid for _, tree in asked for pid in tree]
            signal_processes(outside, signal.SIGTERM)
            wait_for_exit({*outside, *clients}, STOP_GRACE)
            kill({*outside, *clients})
            wake_and_terminate(self._namespace_pids())
            try:
                bwrap.wait(STOP_GRACE * TIMEOUT_SCALE)
            except subprocess.TimeoutExpired:
                kill(self._namespace_pids())
                try:
                    bwrap.wait(5)
                except subprocess.TimeoutExpired:
                    pass
        for client, tree in asked:
            for pid, line in client.finish_end(tree, time.monotonic() + 2).items():
                killed.setdefault(pid, line)
        if bwrap is not None:
            try:
                os.killpg(bwrap.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            try:
                bwrap.wait(10)
            except subprocess.TimeoutExpired:
                pass
        # The kernel ends the rest of the PID namespace when its init dies; that is asynchronous.
        deadline = time.monotonic() + 5 * TIMEOUT_SCALE
        while True:
            alive = sorted(
                {pid for pid in snapshot if process_alive(pid)}
                | set(processes_in_namespace(self.namespaces.get("pid")))
            )
            if not alive or time.monotonic() > deadline:
                break
            signal_processes(alive, signal.SIGKILL)
            time.sleep(0.1)
        survived = {pid: describe_process(pid) for pid in alive}
        self.leftover = sorted(killed.keys() | survived.keys())
        self.leftover_report = [
            f"{line} (did not end when asked; killed)" for pid, line in killed.items() if pid not in survived
        ]
        self.leftover_report += [f"{line} (survived SIGKILL)" for line in survived.values()]
        self._killed = {}
        if self._canary is not None:
            procguard.terminate(self._canary, grace=2.0)
            self._canary = None
        self._collect_logs()
        # What the session left behind, read after everything in it has ended and before its root goes.
        left = {
            name: (self.root / name).read_text(errors="replace") if (self.root / name).is_file() else None
            for name in read
        }
        shutil.rmtree(self.root, ignore_errors=True)
        self.root = None  # type: ignore[assignment]
        self._bwrap = None
        return left

    def assert_ended(self) -> None:
        """Fail, after `stop`, when a process did not end when the session was asked to (see `stop`)."""
        if self.leftover:
            raise AssertionError("processes left in the session's PID namespace:\n" + "\n".join(self.leftover_report))

    def __enter__(self) -> Session:
        return self.start()

    def __exit__(self, *exc) -> None:
        self.stop()

    # -- running things in the session ---------------------------------------

    def _nsenter(self, argv: list[str], cwd: str = "/") -> list[str]:
        return nsenter_argv(self._inner_pid, argv, cwd=cwd, nsenter=str(self.stack.tools["nsenter"]))

    def run(
        self,
        argv: list[str],
        *,
        env: dict[str, str] | None = None,
        timeout: float = 30.0,
        check: bool = True,
        input: str | None = None,
        display: bool = True,
    ) -> subprocess.CompletedProcess:
        """Run a command to completion inside the session and return its output."""
        if not self.alive:
            raise SessionError("the session is not running")
        full = self.client_env() if display else self.sandbox_env()
        full.update(env or {})
        done = subprocess.run(
            self._nsenter(argv),
            env=full,
            input=input,
            capture_output=True,
            text=True,
            timeout=timeout,
            check=False,
        )
        if check and done.returncode != 0:
            raise CommandFailed(argv, done)
        return done

    def spawn(self, argv: list[str], *, name: str | None = None, env: dict[str, str] | None = None) -> Client:
        """Start a long-running program in the session. Its output goes to the artefact logs."""
        if not self.alive:
            raise SessionError("the session is not running")
        label = name or Path(argv[0]).name
        log = self.artefacts / f"{label}-{len(self._spawned)}.log"
        full = self.client_env()
        full.update(env or {})
        process = procguard.popen(
            self._nsenter(argv),
            env=full,
            stdin=subprocess.DEVNULL,
            stdout=log.open("wb"),
            stderr=subprocess.STDOUT,
        )
        client = Client(self, argv, process, log)
        self._spawned.append(client)
        return client

    # -- Gnoblin -------------------------------------------------------------

    def gnoblinctl(self, *args: str, check: bool = True, timeout: float = 15.0) -> str:
        done = self.run(["gnoblinctl", *args], check=check, timeout=timeout)
        return done.stdout

    def _gnoblin_json(self, *args: str) -> dict:
        return json.loads(self.gnoblinctl("--json", *args))

    def _objects(self, kind: str) -> list[dict]:
        """The live objects of one type (`window`, `output`), each as one flat dict: its id and its properties."""
        flat = []
        for item in self._gnoblin_json(kind, "list").get("objects", []):
            flat.append({**{k: v for k, v in item.items() if k != "properties"}, **item.get("properties", {})})
        return flat

    def close_window(self, window: dict) -> None:
        """Ask a window to close. `gnoblinctl window call ID close` is declared but this build serves no method on a window
        (`unknown-member`, docs/desktop-testing.md, "Gnoblin gaps"), so the program that owns it is sent SIGTERM instead."""
        done = self.run(["gnoblinctl", "window", "call", str(window["id"]), "close"], check=False)
        if done.returncode != 0 and window.get("pid"):
            self.run(["kill", "-TERM", str(window["pid"])], check=False)

    def place(self, app_id: str, x: int, y: int, width: int, height: int) -> None:
        """Make the windows of the app `app_id` open floating at (x, y) with a size, by a window rule written to the config and
        reloaded. A move through `gnoblinctl window call ... move` is refused while a plugin holds the tree, so a test that
        needs a window in a place puts it there with a rule before the window opens."""
        config = self.root / "home" / ".config" / "gnoblin" / "config.kdl"
        text = config.read_text()
        rule = f'    rule "place-{app_id}" {{\n        match app-id="{app_id}"\n        position {x} {y}\n        size {width} {height}\n    }}\n'
        if "window-rules {\n" in text:
            text = text.replace("window-rules {\n", "window-rules {\n" + rule, 1)
        else:
            text += "\nwindow-rules {\n" + rule + "}\n"
        config.write_text(text)
        self.gnoblinctl("config", "reload")
        time.sleep(0.8)

    def windows(self) -> list[dict]:
        return self._objects("window")

    def x11_display(self) -> str:
        """The X display of the session's Xwayland (`:0`), as Gnoblin logged it when it started the X server. A client started with
        `DISPLAY` set to it and `GDK_BACKEND=x11` (or Qt's `-platform xcb`) is an X11 window of the session."""
        log = self.log_path("gnoblin.log").read_text(errors="replace")
        numbers = re.findall(r"display_number=(\d+)", log)
        if not numbers:
            raise SessionError("Gnoblin logged no X display: is Xwayland installed?")
        return f":{numbers[-1]}"

    def layers(self) -> list[dict]:
        """Layer-shell surfaces. This Gnoblin has no `layer` object in `gnoblinctl` (docs/desktop-testing.md, "Gnoblin gaps")."""
        raise SessionError(
            "gnoblinctl has no `layer list`: layer-shell surfaces cannot be listed from outside the compositor"
        )

    def layer(self, namespace: str) -> dict | None:
        return next((layer for layer in self.layers() if layer["namespace"] == namespace and layer.get("mapped")), None)

    # -- the Bingux shell ----------------------------------------------------

    def shell_ipc(self, target: str, function: str, *args: str, timeout: float = 15.0) -> str:
        """Call a function of the running shell's IpcHandler (`quickshell ipc call`)."""
        done = self.run(
            [str(self.stack.quickshell), "ipc", "-p", str(self.stack.shell_dir), "call", "--", target, function, *args],
            timeout=timeout,
        )
        return done.stdout.strip()

    def shell_json(self, target: str, function: str, *args: str) -> object:
        return json.loads(self.shell_ipc(target, function, *args))

    # -- waiting -------------------------------------------------------------

    def wait_until(self, check, timeout: float = 20.0, what: str = "the condition", interval: float = 0.25):
        """Poll `check()` until it returns something truthy; return that. Raises with `what` on timeout."""
        deadline = time.monotonic() + timeout * TIMEOUT_SCALE
        last: object = None
        while time.monotonic() < deadline:
            if not self.alive:
                raise SessionError(f"the session ended while waiting for {what}")
            try:
                last = check()
            except (OSError, SessionError, subprocess.SubprocessError, ValueError, KeyError) as error:
                last = error
            else:
                if last:
                    return last
            time.sleep(interval)
        raise TimeoutError(f"timed out after {timeout:.0f}s waiting for {what} (last value: {last!r})")

    # -- clients -------------------------------------------------------------

    def launch(self, argv: list[str], *, title: str | None = None, timeout: float = 30.0, **kwargs) -> Client:
        """Start a program and wait for its window to be mapped. Returns the Client with `window` set."""
        before = {window.get("id") for window in self.windows()}
        client = self.spawn(argv, **kwargs)

        def found():
            if client.process.poll() is not None:
                raise SessionError(f"{argv[0]} exited with {client.process.returncode} before it mapped a window")
            fresh = [w for w in self.windows() if w.get("id") not in before]
            if title is not None:
                fresh = [w for w in fresh if title in (w.get("title") or "")]
            return fresh[0] if fresh else None

        client.window = self.wait_until(found, timeout, f"a window from {' '.join(argv[:2])}")
        return client

    def wait_focused(self, client: Client, timeout: float = 10.0, settle: float = 0.6) -> None:
        """Wait until Gnoblin reports the client's window focused, then give the client time to see it.

        The compositor flag is set when focus is granted; the client learns of it a moment later,
        and keys sent in between are dropped.
        """
        self.wait_until(
            lambda: next((w["focused"] for w in self.windows() if w["id"] == client.window["id"]), False),
            timeout,
            f"{client.argv[0]} to take focus",
        )
        time.sleep(settle)

    # -- input ---------------------------------------------------------------

    def key(self, *chord: str, settle: float = 0.15) -> None:
        """Press a chord: `key("Return")`, `key("Alt_L", "Tab")`. Modifiers are held until the last key is released."""
        self.run(wlinput.wtype_argv(chord))
        time.sleep(settle)

    def key_down(self, keysym: str, settle: float = 0.15) -> None:
        """Press a key and keep it down (`Alt_L`) until `key_up`: the keyboard of `tests/lib/virtual-keyboard.c`."""
        assert self._keyboard is not None, "the session has no keyboard"
        self._keyboard.send(f"down {keysym}")
        time.sleep(settle)

    def key_up(self, keysym: str, settle: float = 0.15) -> None:
        assert self._keyboard is not None, "the session has no keyboard"
        self._keyboard.send(f"up {keysym}")
        time.sleep(settle)

    def key_tap(self, keysym: str, settle: float = 0.15) -> None:
        """Press and release a key while the keys already down stay down: `key_down("Alt_L")`, `key_tap("Tab")`."""
        assert self._keyboard is not None, "the session has no keyboard"
        self._keyboard.send(f"tap {keysym}")
        time.sleep(settle)

    def type(self, text: str, settle: float = 0.15) -> None:
        """Type `text`, one key at a time, each key's press and release sent together.

        A program that repeats a held key by its own clock (the shell host does, after 500 ms) starts to repeat a key whose release
        arrives late, and the process that sends the release is as late as the machine is busy. `wtype` sends a key and waits for the
        compositor before it sends the release, so on a busy machine it holds the key down for as long as that wait. The keyboard of
        `tests/lib/virtual-keyboard.c` writes a tap as one message: nothing can come between the press and the release. Text with a
        character that has no key on the US layout is typed by `wtype`.
        """
        keys = wlinput.strokes(text)
        if keys is None or self._keyboard is None:
            self.run(["wtype", "--", text])
        else:
            shifted = False
            for keysym, shift in keys:
                if shift != shifted:
                    self._keyboard.send(f"{'down' if shift else 'up'} Shift_L")
                    shifted = shift
                self._keyboard.send(f"tap {keysym}")
            if shifted:
                self._keyboard.send("up Shift_L")
        time.sleep(settle)

    def move(self, x: int, y: int, settle: float = 0.1) -> None:
        """Put the pointer at global logical coordinates (x, y)."""
        assert self._pointer is not None, "the session has no pointer"
        left, top, _, _ = self.size
        self._pointer.send(f"move {x - left} {y - top}")
        time.sleep(settle)

    def click(
        self, x: int | None = None, y: int | None = None, button: str = "left", settle: float = 0.3, hold: float = 0.08
    ) -> None:
        """Press and release a button (`left`, `right` or `middle`), at (x, y) when given."""
        assert self._pointer is not None, "the session has no pointer"
        if button not in ("left", "right", "middle"):
            raise SessionError(f"the virtual pointer has no {button!r} button")
        if x is not None and y is not None:
            self.move(x, y)
        self._pointer.send(f"press {button}")
        time.sleep(hold)  # toolkits that handle press and release on separate frames drop a zero-length click
        self._pointer.send(f"release {button}")
        time.sleep(settle)

    def press(self, button: str = "left", settle: float = 0.1) -> None:
        """Hold a button down where the pointer is, until `release`."""
        assert self._pointer is not None, "the session has no pointer"
        if button not in ("left", "right", "middle"):
            raise SessionError(f"the virtual pointer has no {button!r} button")
        self._pointer.send(f"press {button}")
        time.sleep(settle)

    def release(self, button: str = "left", settle: float = 0.3) -> None:
        assert self._pointer is not None, "the session has no pointer"
        self._pointer.send(f"release {button}")
        time.sleep(settle)

    def drag(self, start: tuple[int, int], end: tuple[int, int], *, steps: int = 8, release: bool = True) -> None:
        """Press at `start` and move to `end` in `steps` motions, then let go (or keep the button down with `release=False`)."""
        self.move(*start, settle=0.15)
        self.press()
        for step in range(1, steps + 1):
            self.move(
                round(start[0] + (end[0] - start[0]) * step / steps),
                round(start[1] + (end[1] - start[1]) * step / steps),
                settle=0.04,
            )
        if release:
            self.release()

    def settled(
        self, region: imaging.Box | None = None, timeout: float = 20.0, quiet: float = 0.7
    ) -> imaging.Screenshot:
        """A screenshot taken once `region` has stopped changing for `quiet` seconds (animations, loading)."""
        deadline = time.monotonic() + timeout
        last = self.capture()
        steady_since = time.monotonic()
        while time.monotonic() < deadline:
            time.sleep(0.2)
            now = self.capture()
            if now.changed_fraction(last, region, tolerance=2) > 0.0005:
                steady_since = time.monotonic()
            elif time.monotonic() - steady_since >= quiet:
                return now
            last = now
        raise TimeoutError(f"the screen did not settle in {timeout:.0f}s")

    def hover(self, x: int, y: int, region: imaging.Box, timeout: float = 20.0, minimum: float = 0.01) -> None:
        """Point at (x, y) and wait until `region` of the screen changes: the program under the pointer reacted.

        A toolkit that is still starting up takes the first presses and drops them. Waiting for a
        hover effect shows it is taking input, as a person who sees the row light up would.
        """
        baseline = self.capture()
        flip = [0]

        def reacted() -> bool:
            flip[0] ^= 1
            self.move(x + flip[0], y, settle=0.15)  # each poll is a motion event: the pointer is not still
            return self.capture().changed_fraction(baseline, region) >= minimum

        self.wait_until(reacted, timeout, f"the screen to react to the pointer at ({x}, {y})", interval=0.1)

    def scroll(self, dy: float, settle: float = 0.2) -> None:
        assert self._pointer is not None, "the session has no pointer"
        self._pointer.send(f"scroll {int(dy)}")
        time.sleep(settle)

    def hscroll(self, dx: float, settle: float = 0.2) -> None:
        """A mouse's separate horizontal wheel: `dx` notches, positive to the right."""
        assert self._pointer is not None, "the session has no pointer"
        self._pointer.send(f"hscroll {int(dx)}")
        time.sleep(settle)

    # -- pictures ------------------------------------------------------------

    def capture(self, stem: str = "grim-out", level: int | None = None, cursor: bool = False) -> imaging.Screenshot:
        """Capture the whole stage with grim and return it without keeping the file. Use this when polling.

        Captures that run at the same time (a test that samples a motion with several threads) each need a `stem` of their own.
        A `level` from 0 to 9 sets grim's PNG compression: a low one is quicker to write, which is what a test that has to catch a
        motion wants. With `cursor` the pointer's picture is in the capture (grim's `-c`), as the compositor draws it.
        """
        # grim runs in the sandbox, which cannot see the artefact directory: it writes into the
        # session's /tmp (root/tmp on the host).
        staged = self.root / "tmp" / f"{stem}.png"
        for attempt in range(3):
            staged.unlink(missing_ok=True)
            argv = [
                "grim",
                *(["-c"] if cursor else []),
                *([] if level is None else ["-l", str(level)]),
                f"/tmp/{stem}.png",
            ]
            done = self.run(argv, check=False, timeout=30)
            if done.returncode != 0 or not staged.exists():
                raise SessionError(f"grim failed: {done.stderr.strip()}")
            try:
                shot = imaging.Screenshot.open(staged)
            except imaging.Image.UnidentifiedImageError:
                # grim exited 0 and left a file that is not a picture (seen on a machine under heavy load): take it again.
                if attempt == 2:
                    raise
                continue
            staged.unlink()
            return shot
        raise SessionError("grim left no picture")  # unreachable: the last attempt returns or raises

    def frame_recorder(self) -> frames.FrameRecorder:
        """The session's frame recorder (`frames.py`): every frame the compositor presents between `start()` and `stop()`, each with
        the compositor's time for it. Use it, not `capture`, for anything that happens faster than a screenshot is taken."""
        if self._recorder is None:
            self._recorder = frames.FrameRecorder(self)
        return self._recorder

    def screenshot(self, name: str | None = None) -> imaging.Screenshot:
        """Capture the stage and keep it in the artefact directory as NNN-name.png."""
        shot = self.capture()
        self._shots += 1
        path = self.artefacts / "screenshots" / f"{self._shots:03d}-{name or 'shot'}.png"
        path.parent.mkdir(exist_ok=True)
        imaging.Image.fromarray(shot.pixels).save(path)
        shot.path = path
        return shot

    def frames_around(self, action, seconds: float, samplers: int = 8) -> list[imaging.Screenshot]:
        """Screenshots taken by `samplers` threads, from before `action` runs until `seconds` after it returned, in the order they came back.

        A screenshot is of the screen at one moment inside a `grim` run, and a run takes 100 ms or more (a few hundred on a loaded
        machine, and a click or a `gnoblinctl` call takes as long again), so a thread that starts after the action has returned misses
        a 160 ms motion, and one thread that was already capturing sees it once or twice, or not at all. Threads that start apart
        read the screen at moments that are spread out, so together they see a motion in most runs of it; a test that needs one frame
        of it runs the action again, up to a number of attempts of its own.
        """
        shots: list[imaging.Screenshot] = []
        done = threading.Event()
        lock = threading.Lock()

        def grab(number: int) -> None:
            time.sleep(0.02 * number)
            while not done.is_set():
                shot = self.capture(f"grim-sampler-{number}", level=1)
                with lock:
                    shots.append(shot)

        threads = [threading.Thread(target=grab, args=(number,)) for number in range(samplers)]
        for thread in threads:
            thread.start()
        try:
            action()
            time.sleep(seconds)
        finally:
            done.set()
            for thread in threads:
                thread.join()
        return shots

    # -- logs ----------------------------------------------------------------

    def log_path(self, name: str) -> Path:
        """A live log inside the session root, or the copy in the artefact directory after `stop`."""
        live = self.root / "logs" / name if getattr(self, "root", None) else None
        return live if live and live.exists() else self.artefacts / "logs" / name

    def tail(self, name: str, lines: int = 30) -> str:
        try:
            return "".join(self.log_path(name).read_text(errors="replace").splitlines(keepends=True)[-lines:])
        except OSError:
            return ""

    def _collect_logs(self) -> None:
        destination = self.artefacts / "logs"
        destination.mkdir(exist_ok=True)
        for source in (self.root / "logs").glob("*"):
            shutil.copy2(source, destination / source.name)
        anim = self.root / "tmp" / ANIM_LOG
        if anim.is_file():
            shutil.copy2(anim, destination / ANIM_LOG)
        for source in (self.root / "run" / "quickshell").glob("by-id/*/log.log"):
            shutil.copy2(source, destination / f"quickshell-{source.parent.name}.log")
        (self.artefacts / "stack.json").write_text(json.dumps(self.stack.describe(), indent=2) + "\n")

    def _live_logs(self) -> dict[str, Path]:
        sources: dict[str, Path] = {}
        if getattr(self, "root", None):
            sources.update({path.name: path for path in (self.root / "logs").glob("*.log")})
        for client in self._spawned:
            sources[client.log.name] = client.log
        return sources

    def log_cursor(self) -> dict[str, int]:
        """The current end of every log, to ask later for only what was written after this point."""
        return {name: path.stat().st_size for name, path in self._live_logs().items() if path.exists()}

    def log_report(self, since: dict[str, int] | None = None) -> LogReport:
        return scan_logs(self._live_logs(), since or {})

    def canary(self) -> Canary:
        """What the stall canary measured beside this session: how often and by how much this machine charged a running thread CPU time
        it did not use while the session ran (`bxdesktop.logs.judge_turns`). Only this session's own canary counts: the stall rate
        belongs to the machine and the minutes, and a noisy session before this one says nothing about these."""
        return Canary.read(self.log_path("canary.log"))

    def judge_turns(self, since: dict[str, int] | None = None) -> TurnVerdict:
        """The verdict on the plugin thread's turns in the session's logs (from `since`, a `log_cursor`): see `bxdesktop.logs.judge_turns`.
        `BINGUX_BUDGET_GATE=1` makes it the strict gate of an idle machine."""
        return self.log_report(since).judge_turns(self.canary())

    # -- between tests -------------------------------------------------------

    def reset(self) -> None:
        """Put the desktop back to its idle state: close every client window and every shell panel."""
        asked = []
        for client in list(self._spawned):
            if client.service:
                continue
            self._spawned.remove(client)
            asked.append((client, client.begin_end()))
        deadline = time.monotonic() + 5 * TIMEOUT_SCALE
        for client, tree in asked:
            self.note_killed(client.finish_end(tree, deadline))
        for window in self.windows():
            self.close_window(window)
        if self.desktop == "quickshell":
            for panel in ("search", "calendar", "controls", "notifications", "metrics"):
                self.shell_ipc("shell", "panel", panel, "close")
        left, top, width, height = self.size
        self.move(left + width * 3 // 4, top + height // 2, settle=0.2)  # over bare wallpaper: nothing is hovered
        self.wait_until(lambda: not self.windows(), 10, "every client window to close")
