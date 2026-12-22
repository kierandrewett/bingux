"""The sidebar plugin in a real Gnoblin session (design/surfaces/sidebar.md).

Each test starts its own headless Gnoblin with the `top-bar` and `sidebar` plugins. What is checked is read from `sidebar::status`
(the same keys the QML's `status()` answered) and from screenshots: the top bar's clock is centred in the desktop area the sidebar
leaves, so where the clock is says where the bar is.

The edge gesture is driven with the virtual pointer: it rests 300 ms on the middle 40 % of the edge, the pill shows, a press on the
strip and a drag inward past 6 px starts a drag, and a release of 150 px or more opens the panel.

Differences from the QML shell that remain, each with its reason:

* The terminal and notes panes are empty until their components exist in bingux-ui.
* There is no pop-out window: a plugin cannot make one (design/surfaces/sidebar.md, "Pop-out").
* The dock is not a plugin in this tree yet, so the bar and the OSD stand for the surfaces that keep to the desktop area.
"""

from __future__ import annotations

import json
import time

import pytest
from bxdesktop import Session
from bxdesktop.kdl import Block, SessionConfig, native_plugin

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


@pytest.fixture
def start(request, plugin_stack, artifact_root):
    sidebar = plugin_stack.shell_plugin("bingux-shell-sidebar")
    bar = plugin_stack.shell_plugin("bingux-shell-top-bar")
    if sidebar is None or bar is None:
        pytest.skip(
            "bingux-shell-sidebar or bingux-shell-top-bar is not built: `cargo build --manifest-path shell/Cargo.toml`"
        )
    sessions: list[Session] = []

    def start(files: dict[str, str] | None = None) -> Session:
        label = f"sidebar-{request.node.name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=SessionConfig(
                renderer=request.config.getoption("--renderer"),
                plugins=(
                    Block("safe-areas", switch=True),
                    native_plugin("top-bar", bar),
                    native_plugin("sidebar", sidebar),
                ),
            ),
            services=(),
            env={"BINGUX_REDUCED_MOTION": "1"},
            home_files=files or {},
        )
        sessions.append(session)
        session.start()
        for name in ("top-bar", "sidebar"):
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


def clock_centre(session: Session) -> float:
    """The middle of the bar's clock: the bar is as wide as the desktop area, and the clock is in the middle of it."""
    shot = session.capture()
    box = shot.content_box((WIDTH // 6, 4, WIDTH * 5 // 6, BAR_HEIGHT - 4), pad=0)
    assert box is not None, "no clock in the bar"
    return (box[0] + box[2]) / 2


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
    before = clock_centre(session)
    call(session, "toggle")
    state = wait_open(session, True, "the sidebar to open")
    # 30 % of 1920, less nothing: the width the bar gives up.
    extent = state["surfaceWidth"] - state["contentX"]
    assert extent == 576
    settle(session)
    after = clock_centre(session)
    assert abs((before - after) - extent / 2) <= 4, (before, after, extent)
    call(session, "toggle")
    wait_open(session, False, "the sidebar to close")
    settle(session)
    assert abs(clock_centre(session) - before) <= 4


@pytest.mark.parametrize("edge", ["left", "top", "right"])
def test_the_bar_keeps_to_the_desktop_area_beside_a_sidebar_on_each_edge(start, edge):
    session = start()
    settle(session)
    before = clock_centre(session)
    call(session, "edge", edge)
    session.wait_until(lambda: status(session)["edge"] == edge, 10, f"the {edge} edge")
    call(session, "open")
    state = wait_open(session, True, f"the sidebar to open on the {edge} edge")
    settle(session)
    shift = clock_centre(session) - before
    if edge == "left":
        assert abs(shift - 288) <= 4, shift
    elif edge == "right":
        assert abs(shift + 288) <= 4, shift
    else:
        # A sidebar along the top is under the bar: the bar keeps its width, the panel starts below it.
        assert abs(shift) <= 4, shift
        assert state["contentY"] == BAR_HEIGHT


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
    session.key("Control_L", "Shift_L", "F12")
    wait_open(session, False, "the shortcut to close the sidebar")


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
