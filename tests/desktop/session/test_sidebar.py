"""The sidebar plugin in a real Gnoblin session (design/surfaces/sidebar.md).

Each test starts its own headless Gnoblin with the `top-bar` and `sidebar` plugins (and `dock` or `osd` where a test asks for one).
What is checked is read from `sidebar::status` (the same keys the QML's `status()` answered) and from screenshots: the top bar's
clock is centred in the desktop area the sidebar leaves, so where the clock is says where the bar is.

The edge gesture is driven with the virtual pointer: it rests 300 ms on the middle 40 % of the edge, the pill shows, a press on the
strip and a drag inward past 6 px starts a drag, and a release of 150 px or more opens the panel.

Differences from the QML shell that remain, each with its reason:

* There is no pop-out window: a plugin cannot make one (design/surfaces/sidebar.md, "Pop-out").
"""

from __future__ import annotations

import json
import shutil
import time
from pathlib import Path

import numpy as np
import pytest
from bxdesktop import Session
from bxdesktop.kdl import Block, SessionConfig, native_plugin
from bxdesktop.metricsfeed import MetricsFeed

pytestmark = pytest.mark.needs_gnoblin

MODE = "1920x1080@60"
WIDTH, HEIGHT = 1920, 1080
BAR_HEIGHT = 32
# The keys `sidebar::status` answers (`TerminalSidebar.qml:612-646`).
STATUS_KEYS = {
    "open",
    "detached",
    "sensorVisible",
    "sensorHovered",
    "sensorWidth",
    "sensorHeight",
    "pointerPosition",
    "handleHovered",
    "suspended",
    "fullscreen",
    "reveal",
    "dragging",
    "hinting",
    "pillVisible",
    "pillHovered",
    "pillOpacity",
    "surfaceWidth",
    "surfaceHeight",
    "contentX",
    "contentY",
    "contentHeight",
    "edge",
    "contentType",
    "menuOpen",
    "headerHeight",
    "contentPadding",
    "cornerSize",
}

# The dock's tiles: three pinned applications, none running, so the strip is as wide as the page's formulas say (3 tiles of 72 px,
# 4 px apart, 8 px of padding at each side, `design/surfaces/dock.md`, "Geometry").
DOCK_FILES = {
    ".config/bingux/bingux.toml": (
        '[desktop]\n[desktop.dock_apps]\npinned_apps = ["alpha", "beta", "gamma"]\norder = ["alpha", "beta", "gamma"]\n'
    ),
    **{
        f".local/share/applications/{name}.desktop": (
            f"[Desktop Entry]\nType=Application\nName={name.capitalize()}\nExec=foot -a {name} -T {name} sleep 600\n"
            f"Icon=utilities-terminal\nStartupWMClass={name}\n"
        )
        for name in ("alpha", "beta", "gamma")
    },
}
DOCK_WIDTH = 3 * 72 + 2 * 4 + 16
# The dock's middle row: 8 px above the output's bottom edge, then half of the 88 px strip.
DOCK_ROW = HEIGHT - 8 - 44
# The rows a volume card covers over the default dock: 100 tall, 120 up from the bottom edge, and its outline.
OSD_ROWS = (HEIGHT - 120 - 100 - 4, HEIGHT - 120 + 4)


@pytest.fixture
def start(request, plugin_stack, artifact_root):
    sidebar = plugin_stack.shell_plugin("bingux-shell-sidebar")
    bar = plugin_stack.shell_plugin("bingux-shell-top-bar")
    dock = plugin_stack.shell_plugin("bingux-shell-dock")
    osd = plugin_stack.shell_plugin("bingux-shell-osd")
    capture = plugin_stack.shell_plugin("bingux-shell-capture")
    if sidebar is None or bar is None:
        pytest.skip(
            "bingux-shell-sidebar or bingux-shell-top-bar is not built: `cargo build --manifest-path shell/Cargo.toml`"
        )
    sessions: list[Session] = []

    def start(
        files: dict[str, str] | None = None,
        with_dock: bool = False,
        with_osd: bool = False,
        with_capture: bool = False,
    ) -> Session:
        if with_capture and capture is None:
            pytest.skip("bingux-shell-capture is not built: `cargo build --manifest-path shell/Cargo.toml`")
        if with_dock and dock is None:
            pytest.skip("bingux-shell-dock is not built: `cargo build --manifest-path shell/Cargo.toml`")
        if with_osd and osd is None:
            pytest.skip("bingux-shell-osd is not built: `cargo build --manifest-path shell/Cargo.toml`")
        label = f"sidebar-{request.node.name}"
        plugins = [
            Block("safe-areas", switch=True),
            native_plugin("top-bar", bar),
            native_plugin("sidebar", sidebar),
        ]
        home = dict(files or {})
        if with_capture:
            plugins.append(native_plugin("bingux-capture", capture))
        if with_dock:
            plugins.append(native_plugin("dock", dock))
            home.update(DOCK_FILES)
        if with_osd:
            plugins.append(native_plugin("osd", osd))
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=SessionConfig(renderer=request.config.getoption("--renderer"), plugins=tuple(plugins)),
            services=(),
            env={"BINGUX_REDUCED_MOTION": "1"},
            home_files=home,
        )
        sessions.append(session)
        session.start()
        names = (
            "top-bar",
            "sidebar",
            *(("bingux-capture",) if with_capture else ()),
            *(("dock",) if with_dock else ()),
            *(("osd",) if with_osd else ()),
        )
        for name in names:
            session.wait_until(lambda name=name: plugin_state(session, name) == "running", 30, f"{name} to run")
        output = session._objects("output")[0]["id"]
        session.gnoblinctl("output", "call", str(output), "apply", f"mode={MODE}", "scale=1")
        session.relayout()
        time.sleep(1.5)
        return session

    yield start
    for session in sessions:
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


def plugin_state(session: Session, name: str) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == name), {}).get("state")


def status(session: Session) -> dict:
    return json.loads(session.gnoblinctl("plugin", "call", "sidebar::status").strip())


def call(session: Session, function: str, *args: str) -> str:
    return session.gnoblinctl("plugin", "call", f"sidebar::{function}", *args).strip()


def wait_open(session: Session, want: bool, what: str) -> dict:
    session.wait_until(
        lambda: status(session)["open"] is want and status(session)["reveal"] == (1.0 if want else 0.0), 10, what
    )
    return status(session)


def clock_at(session: Session, centre: float) -> bool:
    """Whether the bar's clock is centred on `centre`: its ink, between the two controls that could be near it, is as wide as a clock
    and as far from `centre` as a pixel or two of rounding."""
    shot = session.capture()
    box = shot.content_box((int(centre) - 110, 4, int(centre) + 110, BAR_HEIGHT - 4), pad=0)
    return box is not None and abs((box[0] + box[2]) / 2 - centre) <= 6


def settle(session: Session) -> None:
    session.move(WIDTH // 2, HEIGHT // 2)
    time.sleep(0.8)


def test_status_has_the_keys_the_qml_status_had_and_a_closed_sidebar_starts_at_rest(start):
    session = start()
    state = status(session)
    assert STATUS_KEYS <= state.keys(), STATUS_KEYS - state.keys()
    assert state["open"] is False and state["edge"] == "right" and state["contentType"] == "terminal"
    assert state["detached"] is False and state["reveal"] == 0.0


def test_the_toggle_export_opens_and_closes_the_panel_and_the_bar_is_centred_in_what_is_left(start):
    session = start()
    settle(session)
    assert clock_at(session, WIDTH / 2), "the clock is in the middle of the output"
    call(session, "toggle")
    state = wait_open(session, True, "the sidebar to open")
    # 30 % of 1920: the width the bar gives up, so the clock is in the middle of what is left.
    assert state["surfaceWidth"] - state["contentX"] == 576
    settle(session)
    session.wait_until(
        lambda: clock_at(session, (WIDTH - 576) / 2), 10, "the clock to move to the middle of what is left"
    )
    call(session, "toggle")
    wait_open(session, False, "the sidebar to close")
    settle(session)
    session.wait_until(lambda: clock_at(session, WIDTH / 2), 10, "the clock to come back")


@pytest.mark.parametrize("edge", ["left", "top", "right"])
def test_the_bar_keeps_to_the_desktop_area_beside_a_sidebar_on_each_edge(start, edge):
    session = start()
    settle(session)
    call(session, "edge", edge)
    session.wait_until(lambda: status(session)["edge"] == edge, 10, f"the {edge} edge")
    call(session, "open")
    state = wait_open(session, True, f"the sidebar to open on the {edge} edge")
    settle(session)
    # A sidebar beside the bar narrows it: the clock is in the middle of what is left. One along the top is under the bar.
    centre = {"left": (576 + WIDTH) / 2, "right": (WIDTH - 576) / 2, "top": WIDTH / 2}[edge]
    session.wait_until(lambda: clock_at(session, centre), 10, f"the clock to be at {centre}")
    if edge == "top":
        assert state["contentY"] == BAR_HEIGHT


def dock_extent(session: Session, left: int, right: int) -> tuple[int, int] | None:
    """Where the dock's strip is on its middle row between the columns `left` and `right`: its first and last column plus one."""
    row = session.capture().pixels[DOCK_ROW, left:right, :3].astype(int)
    columns = np.flatnonzero(np.abs(row - row[4]).max(axis=1) > 6)
    return (left + int(columns.min()), left + int(columns.max()) + 1) if columns.size else None


def dock_is_centred_in(session: Session, left: int, right: int) -> bool:
    extent = dock_extent(session, left, right)
    return (
        extent is not None
        and abs(extent[1] - extent[0] - DOCK_WIDTH) <= 4
        and abs((extent[0] + extent[1]) / 2 - (left + right) / 2) <= 4
    )


@pytest.mark.parametrize("edge", ["right", "left"])
def test_the_dock_keeps_to_the_desktop_area_beside_a_sidebar_on_each_edge(start, edge):
    """The dock takes the sidebar's insets as the bar and the OSD do: its strip stays whole, in the middle of what is left."""
    session = start(with_dock=True)
    settle(session)
    session.wait_until(lambda: dock_is_centred_in(session, 8, WIDTH - 8), 30, "the dock in the middle of the output")
    call(session, "edge", edge)
    session.wait_until(lambda: status(session)["edge"] == edge, 10, f"the {edge} edge")
    call(session, "open")
    wait_open(session, True, f"the sidebar to open on the {edge} edge")
    settle(session)
    # The panel is 30 % of the output wide (576 px); a few pixels beside it are its own outline and the corner join.
    area = (8, WIDTH - 576 - 8) if edge == "right" else (576 + 8, WIDTH - 8)
    try:
        session.wait_until(lambda: dock_is_centred_in(session, *area), 10, f"the dock to centre in {area}")
    except TimeoutError as error:
        session.screenshot(f"dock-beside-the-{edge}-sidebar")
        raise AssertionError(f"{error}; the dock is at {dock_extent(session, *area)}") from error
    call(session, "hide")
    wait_open(session, False, "the sidebar to close")
    settle(session)
    session.wait_until(lambda: dock_is_centred_in(session, 8, WIDTH - 8), 10, "the dock to come back to the middle")


def osd_card_extent(session: Session, left: int, right: int) -> tuple[int, int] | None:
    """The first and last column plus one that a volume card changes in the bottom rows between the columns `left` and `right`: the
    desktop without a card (the card of an earlier call has gone after 1.7 s), then with one."""
    time.sleep(2.0)
    rows = slice(OSD_ROWS[0], OSD_ROWS[1])
    blank = session.capture().pixels[rows, left:right, :3].astype(int)
    session.gnoblinctl("plugin", "call", "osd::show", "audio-volume-medium-symbolic", "Speakers", "0.5", "1.0")
    time.sleep(0.5)
    now = session.capture().pixels[rows, left:right, :3].astype(int)
    columns = np.flatnonzero((np.abs(now - blank).max(axis=2) > 6).any(axis=0))
    return (left + int(columns.min()), left + int(columns.max()) + 1) if columns.size else None


def test_the_osd_card_is_centred_in_what_a_sidebar_opened_by_its_edge_gesture_leaves(start):
    """`OsdSurface.qml:22-25`: the card on the sidebar's output is centred in the area the sidebar leaves, and is as it was when the
    sidebar closes. The panel is opened with the virtual pointer, from the edge, so it keeps the width the drag gave it (338 px
    here, not the 576 px of a panel opened by `open`): the area it leaves is read from the panel's own `contentX`."""
    session = start(with_osd=True)
    settle(session)
    extent = osd_card_extent(session, 8, WIDTH - 8)
    assert extent is not None and abs((extent[0] + extent[1]) / 2 - WIDTH / 2) <= 3, extent
    middle = HEIGHT // 2
    session.move(WIDTH - 2, middle)
    session.wait_until(lambda: status(session)["pillVisible"], 5, "the pill after 300 ms at rest")
    session.drag((WIDTH - 2, middle), (WIDTH - 340, middle))
    wait_open(session, True, "the sidebar to open after the drag")
    settle(session)
    left = int(status(session)["contentX"])
    assert abs(WIDTH - left - 338) <= 2, f"the panel keeps the width of the drag, its content starts at {left}"
    extent = osd_card_extent(session, 8, left - 8)
    assert extent is not None, "a card is drawn beside the sidebar"
    assert abs(extent[1] - extent[0] - 362) <= 4, extent
    assert abs((extent[0] + extent[1]) / 2 - left / 2) <= 3, extent
    session.screenshot("osd-beside-the-sidebar")
    call(session, "hide")
    wait_open(session, False, "the sidebar to close")
    settle(session)
    extent = osd_card_extent(session, 8, WIDTH - 8)
    assert extent is not None and abs((extent[0] + extent[1]) / 2 - WIDTH / 2) <= 3, extent


def test_a_drag_from_the_edge_that_ends_past_150_px_opens_and_one_that_ends_short_does_not(start):
    session = start()
    middle = HEIGHT // 2
    session.move(WIDTH - 2, middle)
    session.wait_until(lambda: status(session)["pillVisible"], 5, "the pill after 300 ms at rest")
    # A release under 150 px closes it again.
    session.drag((WIDTH - 2, middle), (WIDTH - 100, middle))
    time.sleep(0.5)
    assert status(session)["open"] is False
    # A press and a drag of 300 px opens it.
    session.move(WIDTH - 2, middle)
    session.wait_until(lambda: status(session)["pillVisible"], 5, "the pill again")
    session.drag((WIDTH - 2, middle), (WIDTH - 340, middle))
    wait_open(session, True, "the sidebar to open after the drag")


def test_a_click_on_the_strip_pulses_the_pill_and_never_opens(start):
    session = start()
    middle = HEIGHT // 2
    session.move(WIDTH - 2, middle)
    session.wait_until(lambda: status(session)["pillVisible"], 5, "the pill")
    session.click(WIDTH - 2, middle)
    time.sleep(0.5)
    assert status(session)["open"] is False


def test_the_close_shortcut_hides_the_open_panel(start):
    session = start()
    call(session, "open")
    wait_open(session, True, "the sidebar to open")
    session.key_down("Control_L")
    session.key_down("Shift_L")
    session.key_tap("F12")
    session.key_up("Shift_L")
    session.key_up("Control_L")
    try:
        wait_open(session, False, "the shortcut to close the sidebar")
    except TimeoutError as error:
        raise AssertionError(f"{error}; the panel last heard {status(session)['lastKey']!r}") from error


@pytest.mark.parametrize("how", ["held-keys", "chord"])
def test_the_close_shortcut_hides_the_panel_while_the_terminal_has_the_keyboard(start, how):
    """The terminal is the panel that takes most keys: it is clicked and shown to have them (what is typed runs in its shell), and
    the chord still closes the sidebar instead of reaching the shell as an escape sequence."""
    session = start()
    show(session, "terminal")
    session.click(PANEL_LEFT + 200, 200)
    session.type("touch $HOME/the-terminal-has-the-keyboard\n")
    session.wait_until(
        lambda: home_file(session, "the-terminal-has-the-keyboard").exists(), 20, "the shell to run the command"
    )
    if how == "chord":
        session.key("Control_L", "Shift_L", "F12")
    else:
        session.key_down("Control_L")
        session.key_down("Shift_L")
        session.key_tap("F12")
        session.key_up("Shift_L")
        session.key_up("Control_L")
    try:
        wait_open(session, False, "the shortcut to close the sidebar")
    except TimeoutError as error:
        raise AssertionError(f"{error}; the panel last heard {status(session)['lastKey']!r}") from error


def focused_title(session: Session) -> str | None:
    return next((window.get("title") for window in session.windows() if window.get("focused")), None)


def close_chord(session: Session) -> None:
    session.key("Control_L", "Shift_L", "F12")


def test_the_close_shortcut_is_the_panels_only_while_the_panel_has_the_keyboard(start):
    """The chord closes the sidebar when the panel has the keyboard and leaves it alone when a window has it: the window gets it."""
    session = start()
    call(session, "open")
    wait_open(session, True, "the sidebar to open")
    session.launch(["foot", "-T", "other", "sleep", "60"], title="other")
    session.wait_until(lambda: focused_title(session) == "other", 10, "the other window to have the keyboard")
    close_chord(session)
    time.sleep(1.5)
    assert status(session)["open"] is True, "the chord closed the sidebar while a window had the keyboard"
    # A press on the panel gives it the keyboard back, and then the chord is the panel's.
    session.click(PANEL_LEFT + 200, 300)
    session.wait_until(lambda: focused_title(session) != "other", 10, "the panel to take the keyboard back")
    close_chord(session)
    wait_open(session, False, "the chord to close the sidebar once the panel has the keyboard")


def test_a_fullscreen_window_closes_the_sidebar(start):
    session = start()
    call(session, "open")
    wait_open(session, True, "the sidebar to open")
    session.launch(["foot", "--fullscreen", "-T", "full", "sleep", "30"], title="full")
    session.wait_until(
        lambda: status(session)["fullscreen"] and not status(session)["open"],
        15,
        "the sidebar to close under a full screen window",
    )


def test_the_capture_selector_suspends_the_sidebar_while_it_is_open(start):
    """`shell.qml:170` `inputSuspended: captureTool.opened`: the panel hears nothing and the pill and the edge sensor go."""
    session = start(with_capture=True)
    assert not status(session)["suspended"]
    session.key("Alt_L", "s", settle=0.6)
    session.wait_until(lambda: status(session)["suspended"], 15, "the sidebar to be suspended by the selector")
    session.key("Alt_L", "s", settle=0.6)
    session.wait_until(
        lambda: not status(session)["suspended"], 15, "the sidebar to come back when the selector closes"
    )
    session.log_report().assert_clean()


def test_the_picker_menu_opens_and_chooses_a_panel(start):
    session = start()
    call(session, "open")
    wait_open(session, True, "the sidebar to open")
    # The picker is the first control of the panel's header: 8 px in from the panel's edge.
    left = WIDTH - 576
    session.click(left + 60, BAR_HEIGHT // 2)
    session.wait_until(lambda: status(session)["menuOpen"], 5, "the content menu")
    session.click(left + 60, BAR_HEIGHT // 2)
    session.wait_until(lambda: not status(session)["menuOpen"], 5, "the second press to close it")
    call(session, "select", "calendar")
    session.wait_until(lambda: status(session)["contentType"] == "calendar", 5, "the panel to change")


def test_the_cards_follow_an_accent_change(start):
    """The pill and the corner joins are painted by the plugin: when the desktop's accent changes they take the new one, with no
    restart (shell host, `follow`)."""
    session = start()
    before = status(session)["accent"]
    session.run(["gsettings", "set", "org.gnome.desktop.interface", "accent-color", "'red'"])
    session.wait_until(lambda: status(session)["accent"] != before, 15, "the accent to change")
    red = status(session)["accent"]
    channels = [int(red[index : index + 2], 16) for index in (1, 3, 5)]
    assert channels[0] > channels[2], f"{red} is not a red"
    session.run(["gsettings", "set", "org.gnome.desktop.interface", "accent-color", "'blue'"])
    session.wait_until(lambda: status(session)["accent"] == before, 15, "the accent to change back")


def tasks_file(session: Session) -> str:
    path = session.root / "home" / ".config" / "bingux" / "sidebar-tasks.ini"
    return path.read_text() if path.exists() else ""


def test_a_task_is_added_checked_and_kept_in_the_file(start):
    session = start()
    call(session, "open")
    wait_open(session, True, "the sidebar to open")
    call(session, "select", "tasks")
    session.wait_until(lambda: status(session)["contentType"] == "tasks", 5, "the Tasks panel")
    left = WIDTH - 576
    # The input row is 44 px high at the top of the viewport (40 px down, 16 px in); the field starts 38 px along it.
    session.click(left + 16 + 120, 40 + 22)
    session.type("buy milk")
    session.key("Return")
    session.wait_until(lambda: "buy milk" in tasks_file(session), 10, "the task to be written")
    assert '\\"done\\":false' in tasks_file(session)
    # The first row is 48 px high below the field's row and the divider and gap: a click on its text checks it.
    session.click(left + 16 + 120, 40 + 44 + 8 + 1 + 8 + 24)
    session.wait_until(lambda: '\\"done\\":true' in tasks_file(session), 10, "the task to be checked")


PANEL_LEFT = WIDTH - 576
# The viewport: 8 px under the 32 px header, 16 px from the panel's sides.
VIEW = (PANEL_LEFT + 16, BAR_HEIGHT + 8, WIDTH - 16, HEIGHT - 8)


def show(session: Session, panel: str) -> None:
    call(session, "open")
    wait_open(session, True, "the sidebar to open")
    call(session, "select", panel)
    session.wait_until(lambda: status(session)["contentType"] == panel, 5, f"the {panel} panel")
    settle(session)
    time.sleep(0.8)


def home_file(session: Session, name: str) -> Path:
    return session.root / "home" / name


def test_the_terminal_runs_the_shell_and_keeps_it_while_hidden(start):
    session = start()
    show(session, "terminal")
    # A click in the terminal focuses it, as in the QML; what is typed goes to the shell.
    session.click(PANEL_LEFT + 200, 200)
    session.type("touch $HOME/typed-in-the-terminal\n")
    session.wait_until(lambda: home_file(session, "typed-in-the-terminal").exists(), 20, "the shell to run the command")
    # The shell keeps running while another panel shows and while the sidebar is closed.
    session.type("sleep 3; touch $HOME/ran-while-hidden\n")
    time.sleep(0.5)
    call(session, "select", "tasks")
    call(session, "hide")
    wait_open(session, False, "the sidebar to close")
    session.wait_until(lambda: home_file(session, "ran-while-hidden").exists(), 20, "the hidden shell to finish")


def test_the_note_is_typed_and_kept_in_the_file(start):
    session = start()
    show(session, "notes")
    session.click(PANEL_LEFT + 200, 200)
    session.type("a note typed into the sidebar")
    path = session.root / "home" / ".config" / "bingux" / "sidebar-notes.ini"
    session.wait_until(
        lambda: path.exists() and "a note typed into the sidebar" in path.read_text(),
        10,
        "the note to be written",
    )


def test_a_note_typed_just_before_the_session_ends_is_in_its_file(start):
    """The writer's thread dies with the compositor's process, which ends as soon as the plugin thread has returned: the plugin's
    shutdown hook waits for what is queued, so a note typed a moment before logout is kept. The session stops with no wait for the
    file, and the file is read once everything in the session has ended."""
    session = start()
    show(session, "notes")
    session.click(PANEL_LEFT + 200, 200)
    text = "typed just before the session ends"
    session.type(text, settle=0.05)
    notes = "home/.config/bingux/sidebar-notes.ini"
    left = session.stop(read=(notes,))
    assert text in (left[notes] or ""), f"the note file after the session ended: {left[notes]!r}"


def region_ink(session: Session, box=VIEW):
    return session.capture().content_box(box, pad=0)


def test_the_system_panel_shows_its_tabs_and_changes_page(start):
    session = start()
    show(session, "monitor")
    assert region_ink(session) is not None, "the System panel draws something"
    before = session.capture().region(VIEW).copy()
    # The three tabs share the viewport's width, 32 px high at its top: the second is Processes.
    third = (VIEW[2] - VIEW[0]) / 3
    session.click(int(VIEW[0] + third * 1.5), VIEW[1] + 16)
    time.sleep(1.0)
    after = session.capture().region(VIEW)
    assert (before != after).any(), "the page changed"


def test_the_calendar_panel_shows_the_month_and_pages_it(start):
    session = start()
    show(session, "calendar")
    assert region_ink(session) is not None, "the Calendar panel draws something"
    before = session.capture().region(VIEW).copy()
    # The heading's button opens the calendar application; the month card's next arrow is on its title row.
    session.click(VIEW[2] - 8 - 24, VIEW[1] + 8 + 49 + 12 + 12 + 16)
    time.sleep(1.0)
    after = session.capture().region(VIEW)
    assert (before != after).any(), "the month changed"


def test_the_media_panel_with_no_player_says_so(start):
    session = start()
    show(session, "media")
    box = region_ink(session)
    assert box is not None, "the Media panel draws its message"
    middle = (VIEW[0] + VIEW[2]) / 2
    assert abs((box[0] + box[2]) / 2 - middle) <= 8, f"the message is centred in the panel: {box}"


def test_a_panel_that_is_kept_but_not_shown_draws_nothing(start):
    session = start()
    show(session, "tasks")
    show(session, "monitor")
    call(session, "select", "media")
    session.wait_until(lambda: status(session)["contentType"] == "media", 5, "the Media panel")
    settle(session)
    time.sleep(0.8)
    # The Media panel's message is in the middle; the strip along the viewport's left edge is where a hidden panel squeezed to no
    # width would draw a column of single letters.
    strip = (VIEW[0], VIEW[1] + 80, VIEW[0] + 14, HEIGHT - 80)
    assert region_ink(session, strip) is None, "a hidden panel leaks into the viewport"


def test_the_content_menu_is_chosen_with_the_arrow_keys_and_return(start):
    """`MenuNavigator.qml`: the first Down lands on the first row, Down moves on, Return chooses."""
    session = start()
    call(session, "open")
    wait_open(session, True, "the sidebar to open")
    session.click(PANEL_LEFT + 60, BAR_HEIGHT // 2)
    session.wait_until(lambda: status(session)["menuOpen"], 5, "the content menu")
    time.sleep(0.8)
    session.key("Down")
    session.key("Down")
    session.key("Return")
    session.wait_until(lambda: status(session)["contentType"] == "notes", 5, "Return to choose the second row")
    session.wait_until(lambda: not status(session)["menuOpen"], 5, "the menu to close")


# ---- every panel is whole when it is chosen -------------------------------------------------------------------------------------

PANELS = ("terminal", "notes", "monitor", "calendar", "media", "tasks")
# What a panel draws that does not change by itself: the others hold a live chart, a clock or a cursor.
STATIC = ("notes", "media", "tasks")
HEADER = (PANEL_LEFT, 0, WIDTH, BAR_HEIGHT + 2)
BODY = (PANEL_LEFT, BAR_HEIGHT + 2, WIDTH, HEIGHT)


def choose(session: Session, panel: str) -> None:
    call(session, "select", panel)
    session.wait_until(lambda: status(session)["contentType"] == panel, 5, f"the {panel} panel")
    settle(session)
    time.sleep(0.8)


def differing(first, second, box) -> float:
    """The fraction of the pixels of `box` that differ between two screenshots by more than a rounding."""
    return session_difference(first.region(box), second.region(box))


def session_difference(first, second) -> float:
    return float((np.abs(first.astype(np.int16) - second.astype(np.int16)).max(axis=2) > 8).mean())


def test_a_panel_chosen_after_the_others_is_drawn_as_when_it_is_the_first_to_show(start):
    """Each panel is chosen, first when it has never been shown and again after every other one was, as the picker leads to it,
    and compared with the same panel in a session that starts on it: it draws the same header, and (for the panels that hold
    still) the same body, as one that was never hidden. A label drawn over the old one, a message squeezed to a few letters or a
    body drawn in part are what this finds."""
    cycled = start()
    call(cycled, "open")
    wait_open(cycled, True, "the sidebar to open")
    seen = {}
    # The first visit of each panel, in the order the picker's menu would be walked from the top.
    for panel in ("media", "tasks", "notes", "monitor", "calendar", "terminal"):
        call(cycled, "select", panel)
        cycled.wait_until(lambda panel=panel: status(cycled)["contentType"] == panel, 5, f"the {panel} panel")
        time.sleep(2.0)
        seen[f"first {panel}"] = cycled.capture()
        cycled.screenshot(f"first-{panel}")
    for panel in PANELS:
        # Every other panel first, so this one has been kept and hidden, then this one.
        choose(cycled, "tasks" if panel != "tasks" else "notes")
        choose(cycled, panel)
        seen[f"again {panel}"] = cycled.capture()
        cycled.screenshot(f"again-{panel}")
    for panel in PANELS:
        fresh = start({".config/bingux/sidebar.ini": f"[General]\ncontentType={panel}\n"})
        call(fresh, "open")
        wait_open(fresh, True, "the sidebar to open")
        settle(fresh)
        time.sleep(1.5)
        baseline = fresh.capture()
        fresh.screenshot(f"fresh-{panel}")
        assert status(fresh)["contentType"] == panel
        for visit in ("first", "again"):
            shot = seen[f"{visit} {panel}"]
            header = differing(shot, baseline, HEADER)
            assert header < 0.002, (
                f"{panel} ({visit} visit): the header differs from a fresh start by {header:.4f} of its pixels"
            )
            if panel in STATIC:
                body = differing(shot, baseline, BODY)
                assert body < 0.002, (
                    f"{panel} ({visit} visit): the body differs from a fresh start by {body:.4f} of its pixels"
                )


# ---- the tooltip of a row ------------------------------------------------------------------------------------------------------


def test_the_pointer_at_rest_on_a_row_of_the_system_panel_shows_its_tooltip(start):
    """A process row of the System panel has a tooltip card (the command, the memory, the state), drawn above the row in a card of
    its own, so it is not cut by the panel's edge."""
    session = start()
    feed = MetricsFeed(session.root / "run" / "bingux" / "metrics-v1.sock")
    feed.start()
    try:
        show(session, "monitor")
        third = (VIEW[2] - VIEW[0]) / 3
        session.click(int(VIEW[0] + third * 1.5), VIEW[1] + 16)
        # The process table sorts by CPU: the second row is `gnoblin`, 34 px under the first, which is 194 px from the top.
        time.sleep(2.0)
        session.screenshot("process-rows")
        x, y = PANEL_LEFT + 200, 229
        session.move(WIDTH // 2, HEIGHT - 30)
        time.sleep(0.6)
        above = (PANEL_LEFT - 60, max(0, y - 120), WIDTH, y - 14)
        before = session.capture()
        session.move(x, y)
        try:
            session.wait_until(
                lambda: session.capture().changed_fraction(before, above, tolerance=10) > 0.01,
                8,
                "the tooltip card above the row",
            )
        except TimeoutError:
            session.screenshot("no-row-tooltip")
            raise
        session.screenshot("row-tooltip")
        # It goes with the pointer.
        session.move(WIDTH // 2, HEIGHT - 30)
        session.wait_until(
            lambda: session.capture().changed_fraction(before, above, tolerance=10) < 0.003, 8, "the tooltip to go"
        )
    finally:
        feed.close()


def test_the_pointer_at_rest_on_a_button_of_the_media_panel_shows_its_tip(start):
    """The transport buttons draw their own tips inside the panel (a card for the player, paused at the start of a track): the
    pointer walked down the middle of the panel finds a button with a tip above it."""
    session = start()
    source = Path(__file__).resolve().parent.parent / "bxdesktop" / "mpris.py"
    target = session.root / "tmp" / "bin" / "mpris.py"
    target.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy(source, target)
    (session.root / "tmp" / "mpris.log").write_text("")
    session.spawn(["python3", "/tmp/bin/mpris.py", "tester", "tester", "A song", "240", "/tmp/mpris.log"], name="mpris")
    session.wait_until(
        lambda: "tester" in session.run(["busctl", "--user", "list", "--no-pager"], check=False).stdout,
        20,
        "the player on the bus",
    )
    show(session, "media")
    # A player's card starts under the header; the message of an empty panel is in the middle.
    try:
        session.wait_until(
            lambda: (box := region_ink(session)) is not None and box[1] < VIEW[1] + 60, 20, "the player's card"
        )
    except TimeoutError:
        session.screenshot("no-player-card")
        raise
    session.screenshot("media-card")
    session.move(WIDTH // 2, HEIGHT - 30)
    time.sleep(0.6)
    rest = session.capture()
    middle = PANEL_LEFT + 288
    found = None
    for y in range(VIEW[1] + 100, HEIGHT - 40, 12):
        session.move(middle, y)
        time.sleep(1.0)
        above = (middle - 80, y - 80, middle + 80, y - 20)
        if session.capture().changed_fraction(rest, above, tolerance=10) > 0.05:
            found = y
            break
    session.screenshot("media-tip" if found else "media-no-tip")
    assert found is not None, "no button of the media panel showed a tip"


def fake_player(session: Session, *arts: str) -> None:
    """A paused player named `tester` on the session bus, whose tracks name `arts` as their covers one after another."""
    source = Path(__file__).resolve().parent.parent / "bxdesktop" / "mpris.py"
    target = session.root / "tmp" / "bin" / "mpris.py"
    target.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy(source, target)
    (session.root / "tmp" / "mpris.log").write_text("")
    command = ["python3", "/tmp/bin/mpris.py", "tester", "tester", "A song", "240", "/tmp/mpris.log", *arts]
    session.spawn(command, name="mpris")
    session.wait_until(
        lambda: "tester" in session.run(["busctl", "--user", "list", "--no-pager"], check=False).stdout,
        20,
        "the player on the bus",
    )


RED, BLUE = (230, 30, 30), (30, 30, 230)


def serve_covers(session: Session) -> int:
    """A loopback server of two 512 px covers, `one.png` red and `two.png` blue; the port it answers on."""
    from PIL import Image

    covers = session.root / "tmp" / "covers"
    covers.mkdir(parents=True, exist_ok=True)
    for name, colour in (("one", RED), ("two", BLUE)):
        Image.new("RGB", (512, 512), colour).save(covers / f"{name}.png")
    port = 18431
    session.spawn(
        ["python3", "-m", "http.server", str(port), "--bind", "127.0.0.1", "--directory", "/tmp/covers"], name="covers"
    )
    fetch = f"import urllib.request; urllib.request.urlopen('http://127.0.0.1:{port}/one.png')"
    session.wait_until(
        lambda: session.run(["python3", "-c", fetch], check=False).returncode == 0, 20, "the cover server"
    )
    return port


def test_a_cover_the_player_names_by_web_address_is_fetched_and_the_next_one_replaces_it(start):
    """`SidebarMedia.qml` shows the player's `trackArtUrl` whatever its scheme: the card's tile fills with the cover from the
    address, and a track with another cover takes its place (`AlbumArtwork.qml` fades the two, 220 ms)."""
    session = start()
    port = serve_covers(session)
    fake_player(session, f"http://127.0.0.1:{port}/one.png", f"http://127.0.0.1:{port}/two.png")
    show(session, "media")

    def tile(colour):
        return session.capture().find_colour(colour, tolerance=40, box=VIEW)

    try:
        session.wait_until(lambda: tile(RED) is not None, 30, "the first cover on the card")
    except TimeoutError:
        session.screenshot("no-remote-cover")
        raise
    assert tile(BLUE) is None
    session.run(
        [
            "busctl",
            "--user",
            "call",
            "org.mpris.MediaPlayer2.tester",
            "/org/mpris/MediaPlayer2",
            "org.mpris.MediaPlayer2.Player",
            "Next",
        ]
    )
    session.wait_until(
        lambda: tile(BLUE) is not None and tile(RED) is None, 30, "the second cover to take the first one's place"
    )


def test_the_media_card_opens_with_the_art_expanded_and_the_art_tile_folds_and_opens_it(start):
    """`SidebarMedia.qml:46` and `MediaControls.qml`: a player with a cover opens its card with the art as wide as the card, and a
    press on the art folds it to its 48 px tile and opens it again."""
    session = start()
    port = serve_covers(session)
    fake_player(session, f"http://127.0.0.1:{port}/one.png")
    show(session, "media")

    def art():
        return session.capture().find_colour(RED, tolerance=40, box=VIEW)

    def width():
        box = art()
        return 0 if box is None else box[2] - box[0]

    session.wait_until(lambda: width() > 150, 30, "the cover, as wide as the card")
    left, top, right, bottom = art()
    assert abs((right - left) - (bottom - top)) <= 2, "the expanded art is square"
    session.click((left + right) // 2, (top + bottom) // 2, settle=1.0)
    session.wait_until(lambda: 0 < width() <= 56, 10, "the art to fold to its tile")
    left, top, right, bottom = art()
    session.click((left + right) // 2, (top + bottom) // 2, settle=1.0)
    session.wait_until(lambda: width() > 150, 10, "the art to open again")
