"""binguxctl on the plugin session (design/shell.md, "binguxctl").

Each test starts its own headless Gnoblin with the plugins its command family reaches (the top bar, search, the sidebar, the notification
service, the window tools, the switcher and the dock), a private home and the virtual keyboard and pointer, runs `tools/binguxctl/binguxctl.py`
inside the session as the desktop's own programs do, and checks an effect: a panel is drawn, a value reads back, a window comes, goes or
is minimised.

Commands that have no plugin form yet answer with the export they lack (`test_a_command_without_a_plugin_form_says_which_export_it_lacks`);
the capture and emoji commands run when their plugins are built (`test_capture_and_emoji_commands`).

Audio is checked against a private PipeWire graph that the test owns, outside the session, since the session has no sound server.
"""

from __future__ import annotations

import json
import shutil
import stat
import subprocess
import time
import tomllib
from pathlib import Path

import pytest
from bxdesktop import Session
from bxdesktop.kdl import Block, SessionConfig, native_plugin

pytestmark = pytest.mark.needs_gnoblin

BINGUXCTL = Path(__file__).resolve().parents[3] / "tools" / "binguxctl" / "binguxctl.py"
MPRIS = Path(__file__).resolve().parents[1] / "bxdesktop" / "mpris.py"
WIDTH, HEIGHT = 1920, 1080
MIDDLE = (WIDTH // 2 - 220, HEIGHT // 2 - 160, WIDTH // 2 + 220, HEIGHT // 2 + 160)

# The plugin of each name: its block in config.kdl and the crate that builds it.
PLUGINS = {
    "top-bar": ("top-bar", "bingux-shell-top-bar"),
    "search": ("search", "bingux-shell-search"),
    "sidebar": ("sidebar", "bingux-shell-sidebar"),
    "notifications": ("bingux-notifications", "bingux-shell-notifications"),
    "window-tools": ("window-tools", "bingux-shell-window-tools"),
    "switcher": ("switcher", "bingux-shell-switcher"),
    "dock": ("dock", "bingux-shell-dock"),
    "control-centre": ("control-centre", "bingux-shell-control-centre"),
}

LAUNCHER = """#!/bin/sh
# What `bingux-helper launch-application` does for the dock: starts the program of the desktop entry, detached.
export WAYLAND_DISPLAY={display}
while [ "$1" != "--" ]; do shift; done
shift
name="${{1%.desktop}}"
exec setsid -f foot -a "$name" -T "$name" sleep 600
"""

APPS = ("alpha", "beta", "gamma")
EXISTING_USER = {".config/bingux/bingux.toml": "[desktop]\n"}
PINNED = '[desktop]\n\n[desktop.dock_apps]\npinned_apps = ["alpha", "beta"]\norder = ["alpha", "beta"]\n'


def desktop_entry(name: str) -> str:
    return (
        "[Desktop Entry]\nType=Application\n"
        f"Name={name.capitalize()}\nGenericName=Test {name}\nExec=foot -a {name} -T {name} sleep 600\n"
        f"Icon=utilities-terminal\nStartupWMClass={name}\n"
    )


@pytest.fixture
def start(request, plugin_stack, artifact_root):
    """A function that starts a session with the named plugins and a copy of binguxctl in it; every session is stopped afterwards."""
    sessions: list[Session] = []

    def start(
        *names: str, files: dict[str, str] | None = None, label: str = "", layouts: tuple[str, ...] = ()
    ) -> Session:
        blocks: list[Block] = [Block("safe-areas", switch=True)]
        plugins = []
        for name in names:
            block, crate = PLUGINS[name]
            library = plugin_stack.shell_plugin(crate)
            if library is None:
                pytest.skip(f"{crate} is not built: `cargo build --manifest-path shell/Cargo.toml`")
            plugins.append(native_plugin(block, library))
        name = f"binguxctl-{request.node.name}{label}"
        session = Session(
            plugin_stack,
            artifact_root / name,
            name=name,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=SessionConfig(
                renderer=request.config.getoption("--renderer"),
                plugins=(*blocks, *plugins),
                blocks=(
                    (
                        Block(
                            "input-sources",
                            children=tuple(Block(f'source "{id}"', (("type", "xkb"),)) for id in layouts),
                        ),
                    )
                    if layouts
                    else ()
                ),
            ),
            services=(),
            env={"BINGUX_REDUCED_MOTION": "1", "BINGUX_APP_LAUNCHER_HELPER": "/tmp/bin/launch-app"},
            home_files={
                **(EXISTING_USER if files is None else files),
                **({".config/bingux/bingux.toml": PINNED} if "dock" in names and files is None else {}),
                **{f".local/share/applications/{app}.desktop": desktop_entry(app) for app in APPS},
            },
        )
        sessions.append(session)
        session.start()
        bin_dir = session.root / "tmp" / "bin"
        bin_dir.mkdir(parents=True, exist_ok=True)
        shutil.copy(BINGUXCTL, bin_dir / "binguxctl.py")
        helper = bin_dir / "launch-app"
        helper.write_text(LAUNCHER.format(display=session.display))
        helper.chmod(helper.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
        for block, _ in (PLUGINS[name] for name in names):
            session.wait_until(lambda block=block: plugin_state(session, block) == "running", 30, f"{block} to run")
        output = session._objects("output")[0]["id"]
        session.gnoblinctl("output", "call", str(output), "apply", f"mode={WIDTH}x{HEIGHT}@60.000", "scale=1")
        session.relayout()
        time.sleep(1.0)
        session.move(WIDTH // 2, HEIGHT - 4)
        return session

    yield start
    for session in sessions:
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


def plugin_state(session: Session, name: str) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == name), {}).get("state")


def ctl(session: Session, *words: str, timeout: float = 60.0) -> subprocess.CompletedProcess:
    """binguxctl in the session, as a program of the desktop runs it."""
    return session.run(["python3", "/tmp/bin/binguxctl.py", *words], check=False, timeout=timeout)


def ok(session: Session, *words: str):
    """What a binguxctl command printed, as JSON (None when it printed nothing); the command must have succeeded."""
    done = ctl(session, *words)
    assert done.returncode == 0, f"binguxctl {' '.join(words)} failed ({done.returncode}): {done.stdout}{done.stderr}"
    return json.loads(done.stdout) if done.stdout.strip() else None


def refused(session: Session, *words: str) -> str:
    """What a binguxctl command that must fail said: its message, from the error stream or the JSON it printed."""
    done = ctl(session, *words)
    assert done.returncode == 1, (
        f"binguxctl {' '.join(words)} should fail: {done.returncode} {done.stdout}{done.stderr}"
    )
    if done.stdout.strip():
        return json.loads(done.stdout)["error"]
    return done.stderr.strip()


def drawn(session: Session, before, box=None, at_least: float = 0.002, tolerance: int = 8) -> bool:
    """Whether the screen differs from `before` in `box`: a panel came up (or went)."""
    return session.capture().changed_fraction(before, box, tolerance) > at_least


def stays_off(session: Session, before, box=None) -> bool:
    return not drawn(session, before, box)


# ---- status, list, reload -----------------------------------------------------------------------------------------------------


def test_status_lists_every_panel_and_list_every_export(start):
    session = start("top-bar", "search", "sidebar", "notifications")
    state = ok(session, "status")
    assert set(state) == {
        "search", "calendar", "controls", "metrics", "keyboard", "notifications", "capture", "sidebar", "doNotDisturb"
    }, state  # fmt: skip
    assert state["search"] is False and state["calendar"] is False and state["sidebar"] is False
    assert state["controls"] is None and state["capture"] is None, "a plugin that is not loaded leaves its key null"
    exports = ok(session, "list")["exports"]
    for name in ("search::open", "top-bar::panel", "sidebar::toggle", "notifications::history", "notifications::list"):
        assert name in exports, name
    ok(session, "search", "open")
    session.wait_until(lambda: ok(session, "status")["search"] is True, 20, "search to show in the status")


def test_reload_asks_the_session_to_read_its_configuration_again(start):
    session = start("top-bar")
    done = ctl(session, "reload")
    assert done.returncode == 0, done.stdout + done.stderr
    session.wait_until(lambda: plugin_state(session, "top-bar") == "running", 30, "the bar to run again")


# ---- search -------------------------------------------------------------------------------------------------------------------


def test_search_opens_takes_a_query_and_closes(start):
    session = start("top-bar", "search")
    empty = session.capture()
    assert (
        ok(session, "search", "status") == {"open": False, "query": ""}
        or ok(session, "search", "status")["open"] is False
    )
    assert ok(session, "search", "open") == {"ok": True, "open": True}
    session.wait_until(lambda: ok(session, "search", "status")["open"] is True, 20, "search to open")
    session.wait_until(lambda: drawn(session, empty), 20, "the search card to be drawn")
    session.screenshot("search-open")
    ok(session, "search", "query", "2024")
    session.wait_until(
        lambda: ok(session, "search", "status").get("query") == "2024", 20, "the query to read back as text"
    )
    assert ok(session, "search", "close") == {"ok": True, "open": False}
    session.wait_until(lambda: ok(session, "search", "status")["open"] is False, 20, "search to close")
    assert ok(session, "search", "toggle") == {"ok": True, "open": True}
    session.wait_until(lambda: ok(session, "search", "status")["open"] is True, 20, "search to open by toggle")
    assert ok(session, "search", "toggle") == {"ok": True, "open": False}


# ---- the bar's panels ---------------------------------------------------------------------------------------------------------


def test_the_calendar_and_metrics_panels_of_the_bar_open_and_close(start):
    session = start("top-bar")
    bare = session.capture()
    assert ok(session, "calendar", "status") == {"open": False}
    assert ok(session, "calendar", "open") == {"ok": True, "open": True}
    session.wait_until(lambda: ok(session, "calendar", "status") == {"open": True}, 20, "the calendar to open")
    session.wait_until(lambda: drawn(session, bare), 20, "the calendar to be drawn")
    session.screenshot("calendar-open")
    assert ok(session, "calendar", "toggle") == {"ok": True, "open": False}
    session.wait_until(lambda: ok(session, "calendar", "status") == {"open": False}, 20, "the calendar to close")
    session.wait_until(lambda: stays_off(session, bare), 20, "the calendar to be gone")
    assert ok(session, "metrics", "open") == {"ok": True, "open": True}
    session.wait_until(lambda: ok(session, "metrics", "status") == {"open": True}, 20, "metrics to open")
    session.wait_until(lambda: drawn(session, bare), 20, "the metrics card to be drawn")
    # Another panel of the bar replaces it.
    ok(session, "calendar", "open")
    session.wait_until(
        lambda: ok(session, "metrics", "status") == {"open": False}, 20, "metrics to give way to the calendar"
    )
    ok(session, "calendar", "close")
    assert ok(session, "keyboard", "status") == {"open": False}


# ---- notifications and Do Not Disturb -----------------------------------------------------------------------------------------


def notify(session: Session, summary: str, body: str = "body") -> None:
    session.run(
        [
            "gdbus", "call", "--session", "--dest", "org.freedesktop.Notifications", "--object-path", "/org/freedesktop/Notifications",
            "--method", "org.freedesktop.Notifications.Notify", "test", "0", "", summary, body, "['reply', 'Reply']", "{}", "0",
        ]
    )  # fmt: skip


def serving(session: Session) -> bool:
    done = session.run(
        [
            "gdbus", "call", "--session", "--dest", "org.freedesktop.Notifications", "--object-path",
            "/org/freedesktop/Notifications", "--method", "org.freedesktop.Notifications.GetServerInformation",
        ],
        check=False,
    )  # fmt: skip
    return done.returncode == 0 and "gnoblin" in done.stdout.lower()


def test_notifications_list_dismiss_clear_open_and_dnd(start):
    session = start("top-bar", "notifications")
    session.wait_until(lambda: serving(session), 30, "Gnoblin to serve the notification name")
    for summary in ("First", "Second", "Third"):
        notify(session, summary)
    session.wait_until(
        lambda: len(ok(session, "notifications", "list")["notifications"]) == 3, 20, "three cards in the history"
    )
    cards = ok(session, "notifications", "list")["notifications"]
    assert [card["summary"] for card in cards] == ["Third", "Second", "First"], "newest first"
    assert cards[0]["actions"] == [{"id": "reply", "text": "Reply"}], cards[0]
    assert ok(session, "notifications", "dismiss", str(cards[0]["id"])) == {"ok": True}
    session.wait_until(
        lambda: len(ok(session, "notifications", "list")["notifications"]) == 2, 20, "one card dismissed"
    )
    assert "no longer exists" in refused(session, "notifications", "dismiss", "99999")
    assert ok(session, "notifications", "clear") == {"ok": True}
    session.wait_until(
        lambda: ok(session, "notifications", "list")["notifications"] == [], 20, "the history to be empty"
    )
    # The history centre.
    before = session.capture()
    assert ok(session, "notifications", "open") == {"ok": True, "open": True}
    session.wait_until(lambda: ok(session, "notifications", "status") == {"open": True}, 20, "the history to be open")
    session.wait_until(lambda: drawn(session, before, None, 0.0005, 1), 20, "the history centre to be drawn")
    session.screenshot("history-open")
    assert ok(session, "notifications", "close") == {"ok": True, "open": False}
    session.wait_until(lambda: ok(session, "notifications", "status") == {"open": False}, 20, "the history to close")
    # Do Not Disturb.
    assert ok(session, "dnd", "status") == {"enabled": False}
    assert ok(session, "dnd", "on") == {"ok": True, "requested": True}
    assert ok(session, "dnd", "status") == {"enabled": True}
    assert ok(session, "status")["doNotDisturb"] is True
    assert ok(session, "dnd", "toggle") == {"ok": True, "requested": False}
    assert ok(session, "dnd", "status") == {"enabled": False}


# ---- sidebar ------------------------------------------------------------------------------------------------------------------


def test_the_sidebar_opens_selects_a_panel_moves_to_an_edge_and_closes(start):
    session = start("top-bar", "sidebar")
    assert ok(session, "sidebar", "status")["open"] is False
    before = session.capture()
    ok(session, "sidebar", "open")
    session.wait_until(lambda: ok(session, "sidebar", "status")["open"] is True, 20, "the sidebar to open")
    session.wait_until(lambda: drawn(session, before), 20, "the sidebar to be drawn")
    session.screenshot("sidebar-open")
    ok(session, "sidebar", "select", "notes")
    session.wait_until(lambda: ok(session, "sidebar", "status")["contentType"] == "notes", 20, "the notes panel")
    ok(session, "sidebar", "edge", "left")
    session.wait_until(lambda: ok(session, "sidebar", "status")["edge"] == "left", 20, "the left edge")
    ok(session, "sidebar", "close")
    session.wait_until(lambda: ok(session, "sidebar", "status")["open"] is False, 20, "the sidebar to close")
    ok(session, "sidebar", "toggle")
    session.wait_until(lambda: ok(session, "sidebar", "status")["open"] is True, 20, "the sidebar to open by toggle")
    assert "does not pop out" in refused(session, "sidebar", "popout")
    assert "does not pop out" in refused(session, "sidebar", "dock")
    done = ctl(session, "sidebar", "edge", "bottom")
    assert done.returncode == 2, "a bad edge is refused before any call"


# ---- the switcher -------------------------------------------------------------------------------------------------------------


def test_the_switcher_reports_its_state_and_closes(start):
    session = start("switcher")
    status = ok(session, "switcher", "status")
    assert status["active"] is False and status["windows"] == [], status
    assert ctl(session, "switcher", "close").returncode == 0
    assert ok(session, "switcher", "status")["active"] is False


# ---- identify displays and the introduction -----------------------------------------------------------------------------------


def connectors(session: Session) -> list[str]:
    return [output["name"] for output in session._objects("output")]


def test_identify_labels_the_displays_the_settings_page_names_and_hides_them(start):
    session = start("window-tools")
    names = connectors(session)
    assert names, "the session has an output"
    blank = session.capture()
    # The arguments the Settings page runs: `identify show CONNECTOR...` in the order its list shows the displays.
    answer = ok(session, "identify", "show", *names)
    assert answer == {"ok": True, "labelled": names}, answer
    session.wait_until(lambda: drawn(session, blank, None, 0.0003, 1), 20, "a label on the output")
    session.screenshot("identify")
    assert ok(session, "identify", "hide") == {"ok": True}
    session.wait_until(lambda: stays_off(session, blank, MIDDLE), 10, "the label to go")
    assert ok(session, "identify", "show", "Nowhere-9") == {"ok": True, "labelled": []}
    assert ctl(session, "identify", "show", "bad name").returncode == 2


def test_the_introduction_the_settings_page_reopens_is_shown_and_dismissed(start):
    session = start("window-tools", files={})
    session.wait_until(lambda: ok(session, "ipc", "introduction", "status") is not None, 20, "the introduction state")
    ctl(session, "ipc", "introduction", "dismiss")
    session.wait_until(lambda: ok(session, "ipc", "introduction", "status")["open"] is False, 20, "the card to be away")
    blank = session.capture()
    assert ok(session, "ipc", "introduction", "show") is None
    session.wait_until(lambda: ok(session, "ipc", "introduction", "status")["open"] is True, 20, "the card to be shown")
    session.wait_until(lambda: drawn(session, blank, MIDDLE, 0.002, 1), 20, "the introduction to be drawn")
    session.screenshot("introduction")
    ctl(session, "ipc", "introduction", "dismiss")


# ---- the dock, applications and windows ---------------------------------------------------------------------------------------


def toml(session: Session) -> dict:
    return tomllib.loads((session.root / "home" / ".config" / "bingux" / "bingux.toml").read_text())


# ---- the layout import and snapshot -------------------------------------------------------------------------------------------

# A person whose layout only the Quickshell shell saved: the dock's pins in its own file, the sidebar's edge in its own file, the
# bar's order in its own file, and nothing in bingux.toml.
OLD_SHELL_USER = {
    ".config/bingux/bingux.toml": "[desktop]\n",
    ".config/gnoblin/dock.ini": "[dock]\npinnedApps=alpha, beta\norder=beta, alpha\n",
    ".config/bingux/sidebar.ini": "[General]\nedge=left\n",
    ".config/bingux/top-bar.ini": '[General]\norder="tray,capture"\n',
}


def test_the_layout_the_old_shell_saved_is_written_to_bingux_toml_once(start):
    session = start("dock", "sidebar", "control-centre", files=OLD_SHELL_USER)
    session.wait_until(lambda: toml(session)["desktop"].get("layout_version") == 1, 60, "the layout to be imported")
    desktop = toml(session)["desktop"]
    assert desktop["dock_apps"]["pinned_apps"] == ["alpha", "beta"], desktop
    assert desktop["dock_apps"]["order"] == ["beta", "alpha"], desktop
    assert desktop["sidebar_edge"] == "left", desktop
    assert desktop["layout"]["top-right"][:2] == ["tray", "capture"], desktop["layout"]
    assert desktop["layout"]["sidebar"] == ["terminal", "notes", "monitor", "calendar", "media", "tasks"]
    assert set(desktop["control_centre"]) == {"vpn", "dnd", "night_light", "power", "awake"}
    assert "control-centre" in desktop["control_layout"]["groups"]
    assert (session.root / "home" / ".config" / "bingux" / "layout-before-import.json").is_file()
    # The snapshot the session answers is the layout it runs with: what `binguxctl ipc shell layoutSnapshot` prints.
    snapshot = ok(session, "ipc", "shell", "layoutSnapshot")
    assert snapshot["version"] == 1 and snapshot["controlCentreReady"] is True, snapshot
    assert snapshot["dock"]["pinnedApps"] == ["alpha", "beta"], snapshot["dock"]
    assert snapshot["sidebar"]["edge"] == "left", snapshot["sidebar"]
    # Imported once: the file stays as the import left it.
    written = (session.root / "home" / ".config" / "bingux" / "bingux.toml").read_text()
    time.sleep(1.5)
    assert (session.root / "home" / ".config" / "bingux" / "bingux.toml").read_text() == written


def window_of(session: Session, app: str) -> dict | None:
    return next((window for window in session.windows() if window.get("app_id") == app), None)


def test_apps_list_and_launch_and_the_dock_commands(start):
    session = start("top-bar", "dock")
    apps = ok(session, "apps", "list")["apps"]
    assert {"alpha.desktop", "beta.desktop", "gamma.desktop"} <= {app["id"] for app in apps}, apps
    assert [app["id"] for app in ok(session, "apps", "list", "TEST GAMMA")["apps"]] == ["gamma.desktop"], (
        "the generic name matches"
    )
    assert "not found" in refused(session, "apps", "launch", "nothing.here")
    # Launching starts the program, with the dock's launch feedback, for an app the dock does not show too.
    answer = ok(session, "apps", "launch", "gamma")
    assert answer == {"ok": True, "pending": True, "id": "gamma.desktop"}, answer
    session.wait_until(lambda: window_of(session, "gamma") is not None, 30, "gamma's window")
    listing = ok(session, "dock", "list")["apps"]
    assert [(tile["id"], tile["pinned"]) for tile in listing] == [("alpha", True), ("beta", True), ("gamma", False)], (
        listing
    )
    assert listing[2]["windows"] == 1 and listing[2]["name"] == "Gamma"
    # Pin, unpin and move save what the dock saves for a pointer.
    assert ok(session, "dock", "pin", "gamma") == {"ok": True}
    session.wait_until(
        lambda: "gamma" in toml(session)["desktop"]["dock_apps"]["pinned_apps"], 20, "the pin to be saved"
    )
    assert ok(session, "dock", "move", "gamma", "0") == {"ok": True}
    session.wait_until(
        lambda: toml(session)["desktop"]["dock_apps"]["order"][0] == "gamma", 20, "the new order to be saved"
    )
    assert ok(session, "dock", "unpin", "gamma") == {"ok": True}
    session.wait_until(
        lambda: "gamma" not in toml(session)["desktop"]["dock_apps"]["pinned_apps"], 20, "the unpin to be saved"
    )
    assert "no longer exists" in refused(session, "dock", "pin", "nothing")
    assert "across dock sections" in refused(session, "dock", "move", "alpha", "2")
    # Launch and activate.
    assert ok(session, "dock", "launch", "beta") == {"ok": True}
    session.wait_until(lambda: window_of(session, "beta") is not None, 30, "beta's window")
    assert ok(session, "dock", "activate", "alpha") == {"ok": True}
    session.wait_until(
        lambda: window_of(session, "alpha") is not None, 30, "alpha's window, started because it had none"
    )


def test_windows_list_minimise_restore_activate_and_close(start):
    session = start("top-bar", "dock")
    session.launch(["foot", "-a", "alpha", "-T", "alpha", "sleep", "600"], title="alpha")
    session.launch(["foot", "-a", "beta", "-T", "beta", "sleep", "600"], title="beta")

    def listed():
        return {window["appId"]: window for window in ok(session, "windows", "list")["windows"]}

    session.wait_until(lambda: {"alpha", "beta"} <= set(listed()), 20, "both windows in the list")
    alpha, beta = listed()["alpha"], listed()["beta"]
    assert alpha["title"] == "alpha" and alpha["minimized"] is False
    assert ok(session, "windows", "minimize", alpha["id"]) == {"ok": True}
    session.wait_until(lambda: listed()["alpha"]["minimized"] is True, 20, "alpha to be minimised")
    assert ok(session, "windows", "restore", alpha["id"]) == {"ok": True}
    session.wait_until(lambda: listed()["alpha"]["minimized"] is False, 20, "alpha to come back")
    assert ok(session, "windows", "activate", beta["id"]) == {"ok": True}
    session.wait_until(lambda: listed()["beta"]["active"] is True, 20, "beta to have the keyboard")
    assert ok(session, "windows", "close", alpha["id"]) == {"ok": True}
    session.wait_until(lambda: "alpha" not in listed(), 20, "alpha's window to close")
    assert "no longer exists" in refused(session, "windows", "close", alpha["id"])


# ---- media --------------------------------------------------------------------------------------------------------------------


def test_media_lists_controls_and_seeks_a_player(start):
    session = start("top-bar")
    target = session.root / "tmp" / "bin" / "mpris.py"
    shutil.copy(MPRIS, target)
    log = session.root / "tmp" / "mpris.log"
    log.write_text("")
    session.spawn(["python3", "/tmp/bin/mpris.py", "test", "alpha", "A song", "240", "/tmp/mpris.log"], name="mpris")
    session.wait_until(
        lambda: (
            "org.mpris.MediaPlayer2.test" in session.run(["busctl", "--user", "list", "--no-pager"], check=False).stdout
        ),
        20,
        "the player on the bus",
    )
    players = ok(session, "media", "list")["players"]
    assert [player["id"] for player in players] == ["org.mpris.MediaPlayer2.test"], players
    player = ok(session, "media", "status")
    assert (player["title"], player["playing"], player["length"]) == ("A song", False, 240.0), player
    assert ok(session, "media", "toggle") == {"ok": True}
    session.wait_until(lambda: ok(session, "media", "status")["playing"] is True, 20, "the player to play")
    assert "Play" in log.read_text().split()
    assert ok(session, "media", "next", "--player", "org.mpris.MediaPlayer2.test") == {"ok": True}
    session.wait_until(lambda: "Next" in log.read_text().split(), 20, "the player to hear Next")
    assert ok(session, "media", "seek", "30") == {"ok": True}
    session.wait_until(lambda: "SetPosition 30.0" in log.read_text(), 20, "the player to hear the position")
    assert ok(session, "media", "toggle") == {"ok": True}
    session.wait_until(lambda: ok(session, "media", "status")["playing"] is False, 20, "the player to pause")
    assert "not found" in refused(session, "media", "status", "--player", "org.mpris.MediaPlayer2.other")


# ---- audio --------------------------------------------------------------------------------------------------------------------


@pytest.mark.skipif(
    not (
        shutil.which("pipewire") and shutil.which("wireplumber") and shutil.which("wpctl") and shutil.which("pw-dump")
    ),
    reason="needs PipeWire, WirePlumber and wpctl",
)
def test_audio_volume_mute_and_devices_follow_the_sound_server():
    from bxdesktop.pwgraph import MICROPHONE, SPEAKER, PrivateGraph

    graph = PrivateGraph()
    graph.start()
    if SPEAKER not in graph.run(["wpctl", "status"]).stdout:
        graph.stop()
        pytest.skip("the private PipeWire graph has no null sink on this machine: audio is not checked here")

    def audio(*words: str):
        done = subprocess.run(
            ["python3", str(BINGUXCTL), "audio", *words],
            env=graph.env,
            capture_output=True,
            text=True,
            timeout=30,
            check=False,
        )
        assert done.returncode == 0, done.stdout + done.stderr
        return json.loads(done.stdout)

    try:
        got = audio("volume", "40")
        assert got == {"volume": 40, "muted": False, "input": False}, (
            got,
            graph.run(["wpctl", "get-volume", "@DEFAULT_AUDIO_SINK@"]).stdout,
            graph.run(["wpctl", "status"]).stdout,
        )
        assert audio("up", "5")["volume"] == 45
        assert audio("down", "10")["volume"] == 35
        assert audio("mute")["muted"] is True
        assert audio("status") == {"volume": 35, "muted": True, "input": False}
        assert audio("unmute")["muted"] is False
        assert audio("toggle")["muted"] is True
        audio("unmute")
        assert audio("volume", "20", "--input") == {"volume": 20, "muted": False, "input": True}
        assert audio("status")["volume"] == 35, "the microphone's gain is not the speaker's volume"
        devices = audio("devices")
        assert devices["input"] is False
        assert [(device["id"], device["selected"]) for device in devices["devices"]] == [(SPEAKER, True)], devices
        sources = audio("devices", "--input")
        assert MICROPHONE in [device["id"] for device in sources["devices"]], sources
        assert audio("select", SPEAKER) == {"ok": True, "pending": True, "id": SPEAKER}
    finally:
        graph.stop()
        shutil.rmtree(graph.root, ignore_errors=True)


# ---- privacy and the approval of global shortcuts -----------------------------------------------------------------------------


def test_privacy_status_reports_the_devices_in_use(start):
    session = start("top-bar")
    status = ok(session, "privacy", "status")
    assert set(status) == {"available", "microphoneCaptures", "cameraInUse", "microphoneApps"}, status
    assert status["microphoneCaptures"] is False and status["cameraInUse"] is False
    assert status["microphoneApps"] == []


def test_keyboard_lists_selects_and_cycles_the_seats_layouts(start):
    """`keyboard list|select|next|previous` are the bar's `top-bar::keyboard` and `keyboard-select`: the layout in use is read back
    from the seat after each command, so a command that only said it was sent would not pass."""
    session = start("top-bar", layouts=("us", "de", "fr"))

    def in_use() -> str:
        listed = ok(session, "keyboard", "list")
        assert listed["ready"] is True and listed["busy"] is False and listed["error"] is None, listed
        assert [source["id"] for source in listed["sources"]] == ["us", "de", "fr"], listed
        assert {source["type"] for source in listed["sources"]} == {"xkb"}
        assert all(source["name"] for source in listed["sources"]), listed
        (chosen,) = [source["id"] for source in listed["sources"] if source["selected"]]
        return chosen

    session.wait_until(lambda: ok(session, "keyboard", "list")["ready"], 30, "the bar to read the seat's layouts")
    assert in_use() == "us"
    assert ok(session, "keyboard", "select", "xkb", "fr") == {"ok": True, "pending": True}
    session.wait_until(lambda: in_use() == "fr", 20, "the seat to switch to the layout chosen")
    ok(session, "keyboard", "next")
    session.wait_until(lambda: in_use() == "us", 20, "next to wrap round to the first layout")
    ok(session, "keyboard", "previous")
    session.wait_until(lambda: in_use() == "fr", 20, "previous to wrap round to the last layout")
    assert refused(session, "keyboard", "select", "xkb", "zz") == "Keyboard source not found; use keyboard list"
    assert in_use() == "fr", "a refused choice leaves the layout"


SHORTCUTS = json.dumps(
    {
        "mode": "bind",
        "request": {
            "name": "Recorder",
            "shortcuts": [
                {"id": "start", "description": "Start recording", "accelerator": "CTRL+F9"},
                {"id": "stop", "description": "Stop recording", "accelerator": "CTRL+F10"},
            ],
        },
    }
)


def test_the_portals_shortcut_request_is_approved_denied_and_cancelled_through_the_dialog(start):
    session = start("window-tools")
    blank = session.capture()
    assert ok(session, "ipc", "shortcuts", "requestShortcuts", "grant-1", SHORTCUTS) == {"ok": True}
    assert ok(session, "ipc", "shortcuts", "requestResult", "grant-1")["state"] == "pending"
    session.wait_until(lambda: drawn(session, blank, None, 0.002, 1), 20, "the approval dialog")
    session.screenshot("shortcuts-dialog")
    # One request at a time, and an ID is used once.
    assert (
        refused(session, "ipc", "shortcuts", "requestShortcuts", "grant-2", SHORTCUTS)
        == "Another shortcut request is pending"
    )
    # "Allow" has the keyboard: Return approves every shortcut that has keys.
    session.key("Return")
    session.wait_until(
        lambda: ok(session, "ipc", "shortcuts", "requestResult", "grant-1")["state"] == "approved", 20, "the grant"
    )
    result = ok(session, "ipc", "shortcuts", "requestResult", "grant-1")
    assert result["approved"] == [
        {"id": "start", "accelerator": "CTRL+F9"},
        {"id": "stop", "accelerator": "CTRL+F10"},
    ], result
    session.wait_until(lambda: stays_off(session, blank), 20, "the dialog to go")
    # Escape refuses.
    assert ok(session, "ipc", "shortcuts", "requestShortcuts", "grant-2", SHORTCUTS) == {"ok": True}
    session.wait_until(lambda: drawn(session, blank, None, 0.002, 1), 20, "the second dialog")
    session.key("Escape")
    session.wait_until(
        lambda: ok(session, "ipc", "shortcuts", "requestResult", "grant-2")["state"] == "denied", 20, "the refusal"
    )
    assert ok(session, "ipc", "shortcuts", "requestResult", "grant-2")["approved"] == []
    # The application goes away: the request is cancelled and its dialog with it.
    assert ok(session, "ipc", "shortcuts", "requestShortcuts", "grant-3", SHORTCUTS) == {"ok": True}
    assert ok(session, "ipc", "shortcuts", "cancelRequest", "grant-3") == {"ok": True}
    assert ok(session, "ipc", "shortcuts", "requestResult", "grant-3")["state"] == "cancelled"
    session.wait_until(lambda: stays_off(session, blank), 20, "the cancelled dialog to go")
    assert ok(session, "ipc", "shortcuts", "requestResult", "never")["state"] == "unknown"


SWITCHED = json.dumps(
    {
        "mode": "bind",
        "request": {
            "name": "Recorder",
            "shortcuts": [
                {"id": "start", "description": "Start recording", "accelerator": "CTRL+F9"},
                {"id": "stop", "description": "Stop recording", "accelerator": "CTRL+F10"},
                {"id": "pause", "description": "Pause recording", "accelerator": ""},
            ],
        },
    }
)


def card_box(session: Session, blank):
    """The dialog's box on the screen, from what came up over `blank` (a shadow or a soft edge is under the tolerance)."""
    return session.capture().changed_box(blank, tolerance=24)


def switch_centres(session: Session, blank) -> list[tuple[int, int]]:
    """Where the dialog's switches are, from the top: runs of 16 to 24 rows in the switch column (36 px wide, 12 px in from the
    card's right edge) that differ from the card's fill."""
    shot = session.capture()
    box = shot.changed_box(blank, tolerance=24)
    if box is None:
        return []
    left, top, right, bottom = box
    centre_x = right - 12 - 18
    fill = shot.pixels[(top + bottom) // 2, right - 4].astype(int)
    column = shot.pixels[top:bottom, centre_x - 3 : centre_x + 4].astype(int)
    marked = (abs(column - fill).max(axis=2) > 14).all(axis=1)
    runs, start = [], None
    for row, on in enumerate([*marked, False]):
        if on and start is None:
            start = row
        elif not on and start is not None:
            if 16 <= row - start <= 24:
                runs.append((centre_x, top + (start + row) // 2))
            start = None
    return runs


def allow_button(session: Session, blank) -> tuple[int, int]:
    """The middle of Allow, the right-hand button: 12 px in from the card's right and bottom edges, 36 px high."""
    _, _, right, bottom = card_box(session, blank)
    return right - 12 - 20, bottom - 12 - 18


def request_result(session: Session, id: str) -> dict:
    return ok(session, "ipc", "shortcuts", "requestResult", id)


def test_a_row_switched_off_with_the_pointer_or_the_keyboard_is_left_out_of_the_grant(start):
    session = start("window-tools")
    blank = session.capture()

    # The pointer: switch "Stop recording" off, then press Allow.
    assert ok(session, "ipc", "shortcuts", "requestShortcuts", "pointer", SWITCHED) == {"ok": True}
    session.wait_until(lambda: drawn(session, blank, None, 0.002, 1), 20, "the dialog")
    time.sleep(1.0)
    session.screenshot("shortcut-rows")
    session.wait_until(lambda: len(switch_centres(session, blank)) == 3, 20, "three switches on the dialog")
    centres = switch_centres(session, blank)
    session.click(*centres[1])
    time.sleep(0.5)
    session.screenshot("shortcut-rows-pointer")
    # A row without keys has a switch that cannot be moved.
    session.click(*centres[2])
    time.sleep(0.4)
    assert request_result(session, "pointer")["state"] == "pending"
    session.click(*allow_button(session, blank))
    session.wait_until(lambda: request_result(session, "pointer")["state"] == "approved", 20, "the grant")
    assert request_result(session, "pointer")["approved"] == [{"id": "start", "accelerator": "CTRL+F9"}]
    session.wait_until(lambda: stays_off(session, blank), 20, "the dialog to go")

    # The keyboard: a press on the first switch turns it off and gives it the keyboard; Tab goes to the second switch (the row
    # without keys is skipped by Tab after it) and Space turns it off. Both rows off leaves Allow inert; a press turns the
    # second back on, and Tab, Tab, Return (over Deny to Allow) grants only that row.
    assert ok(session, "ipc", "shortcuts", "requestShortcuts", "keys", SWITCHED) == {"ok": True}
    session.wait_until(lambda: drawn(session, blank, None, 0.002, 1), 20, "the second dialog")
    session.wait_until(lambda: len(switch_centres(session, blank)) == 3, 20, "three switches on the second dialog")
    session.click(*switch_centres(session, blank)[0])
    session.key("Tab")
    session.key("space")
    time.sleep(0.5)
    session.screenshot("shortcut-rows-keyboard-none")
    session.click(*allow_button(session, blank))
    time.sleep(0.5)
    assert request_result(session, "keys")["state"] == "pending", "Allow does nothing while no row with keys is on"
    session.click(*switch_centres(session, blank)[1])  # "Stop recording" back on, with the keyboard
    session.key("Tab")  # Deny
    session.key("Tab")  # Allow
    session.key("Return")
    session.wait_until(lambda: request_result(session, "keys")["state"] == "approved", 20, "the second grant")
    assert request_result(session, "keys")["approved"] == [{"id": "stop", "accelerator": "CTRL+F10"}]
    session.wait_until(lambda: stays_off(session, blank), 20, "the second dialog to go")


def shift_tab(session: Session) -> None:
    """Shift+Tab as a keyboard sends it: the Shift key goes down, Tab is pressed and let go, the Shift key goes up. (`wtype -M
    shift` sets the modifier and sends no Shift key, and its one-key keymap names the key `Tab` whatever is held.)"""
    session.key_down("Shift_L")
    session.key_tap("Tab")
    session.key_up("Shift_L")


def test_shift_tab_walks_the_dialogs_controls_backwards_and_wraps_at_the_first(start):
    session = start("window-tools")
    blank = session.capture()
    assert ok(session, "ipc", "shortcuts", "requestShortcuts", "back", SWITCHED) == {"ok": True}
    session.wait_until(lambda: drawn(session, blank, None, 0.002, 1), 20, "the dialog")
    session.wait_until(lambda: len(switch_centres(session, blank)) == 3, 20, "three switches on the dialog")
    time.sleep(0.5)
    # The controls in order are the switch of "Start recording", the switch of "Stop recording" (the row without keys has a
    # switch that cannot take the keyboard), Deny and Allow, and Allow has the keyboard when the card opens. Shift+Tab three
    # times goes back over Deny and "Stop recording" to "Start recording": Space turns it off, and a Shift+Tab off the first
    # control wraps to Allow, so Return grants the one row left on. A Shift+Tab that went forward would have reached Deny with
    # the third press, and Space would have refused the request.
    for _ in range(3):
        shift_tab(session)
    session.key("space")
    time.sleep(0.4)
    assert request_result(session, "back")["state"] == "pending", "Space pressed Deny, so Shift+Tab went forward"
    shift_tab(session)
    session.key("Return")
    session.wait_until(lambda: request_result(session, "back")["state"] == "approved", 20, "the grant")
    assert request_result(session, "back")["approved"] == [{"id": "stop", "accelerator": "CTRL+F10"}]
    session.wait_until(lambda: stays_off(session, blank), 20, "the dialog to go")


def test_the_approval_dialog_is_in_the_middle_of_the_output(start):
    session = start("window-tools")
    blank = session.capture()
    assert ok(session, "ipc", "shortcuts", "requestShortcuts", "middle", SWITCHED) == {"ok": True}
    session.wait_until(lambda: drawn(session, blank, None, 0.002, 1), 20, "the dialog")
    session.wait_until(lambda: len(switch_centres(session, blank)) == 3, 20, "three switches on the dialog")
    time.sleep(0.5)
    left, top, right, bottom = card_box(session, blank)
    x, y, width, height = session.size
    assert abs((left + right) / 2 - (x + width / 2)) <= 2, (
        f"the card is centred across the output {session.size}: {(left, top, right, bottom)}"
    )
    assert abs((top + bottom) / 2 - (y + height / 2)) <= 2, (
        f"the card is centred down the output {session.size}: {(left, top, right, bottom)}"
    )
    assert ok(session, "ipc", "shortcuts", "cancelRequest", "middle") == {"ok": True}


# ---- what has no plugin form yet ----------------------------------------------------------------------------------------------


def test_a_command_without_a_plugin_form_says_which_export_it_lacks(start):
    session = start("top-bar")
    for words, export in (
        (("network", "list"), "controls::network"),
        (("bluetooth", "list"), "controls::bluetooth"),
        (("vpn", "status"), "controls::vpn"),
        (("power", "status"), "controls::power"),
        (("night-light", "status"), "controls::night_light"),
        (("awake", "status"), "controls::awake"),
        (("controls", "list"), "controls::visibility"),
    ):
        message = refused(session, *words)
        assert export in message, (words, message)
    assert "controls::panel is not exported" in refused(session, "controls", "open")
