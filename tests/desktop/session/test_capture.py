"""The capture tool plugin in a real Gnoblin session (design/surfaces/capture.md).

Each test starts its own headless Gnoblin with only the `bingux-capture` plugin, the virtual keyboard and the virtual pointer, and a
private preferences file. The selector and the toolbar are read from screenshots (what is shaded, where the border and the toolbar
are) and from the plugin's `capture::status` export (what the tool holds), and what it keeps is read from the preferences file.

Differences from the QML shell that remain, each with its reason:

* The shutter is off and the selector shows the live desktop under its shade: Gnoblin gives a plugin neither the pixels of an output nor
  a way to write a file or record (design/surfaces/capture.md). The tests check what the tool does instead: the shutter stays off, Return
  does nothing, and the line at the top says why.
* The toolbar's buttons have no tooltips: the shell has no shared tooltip card yet.
* The close button is a card of its own and is not reached with Tab.
* The card's corners and outlines are node effects, so their anti-aliasing differs from Qt's by a few levels at the corners.
"""

from __future__ import annotations

import json
import time
from pathlib import Path

import numpy as np
import pytest
from bxdesktop import Session
from bxdesktop.kdl import SessionConfig, native_plugin

pytestmark = pytest.mark.needs_gnoblin

OUTPUT = (1920, 1080)
REGION = (384, 216, 1152, 540)
CARD = (800, 880, 320, 176)
WHITE = np.array([255, 255, 255])


@pytest.fixture
def capture_binary(plugin_stack):
    binary = plugin_stack.shell_plugin("bingux-shell-capture")
    if binary is None:
        pytest.skip(
            "bingux-shell-capture is not built: `cargo build --manifest-path shell/Cargo.toml` and set BINGUX_SHELL_TARGET"
        )
    return binary


@pytest.fixture
def start(request, plugin_stack, artifact_root, capture_binary, tmp_path):
    sessions: list[Session] = []

    def start(name: str = "") -> tuple[Session, Path]:
        config = SessionConfig(
            renderer=request.config.getoption("--renderer"),
            plugins=(native_plugin("bingux-capture", capture_binary),),
        )
        label = f"capture-{request.node.name}{name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
        )
        sessions.append(session)
        session.start()
        session.wait_until(lambda: plugin_state(session) == "running", 30, "the capture plugin to run")
        use_1080p(session)
        return session, session.root / "home" / ".config" / "bingux" / "capture.ini"

    yield start
    for session in sessions:
        session.stop()
        session.assert_ended()


def use_1080p(session: Session) -> None:
    """A headless output is 1024 by 768 until told otherwise; the numbers of the QML's reference are of 1920 by 1080."""
    output = session._objects("output")[0]["id"]
    session.gnoblinctl("output", "call", str(output), "apply", "mode=1920x1080@60.000", "scale=1")
    session.relayout()
    time.sleep(1.0)


def plugin_state(session: Session) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == "bingux-capture"), {}).get("state")


def status(session: Session) -> dict:
    """What `capture::status` answers."""
    answer = session.gnoblinctl("--json", "plugin", "call", "capture::status").strip()

    def find(value):
        if isinstance(value, str):
            try:
                return find(json.loads(value))
            except ValueError:
                return None
        if isinstance(value, dict):
            if "opened" in value:
                return value
            for inner in value.values():
                found = find(inner)
                if found is not None:
                    return found
        return None

    found = find(answer)
    assert found is not None, f"capture::status answered {answer!r}"
    return found


def open_tool(session: Session) -> None:
    session.key("Alt_L", "s", settle=0.3)
    session.wait_until(lambda: status(session)["opened"], 10, "the selector to open")
    session.wait_until(lambda: status(session)["toolbar"] is not None, 10, "the toolbar")
    time.sleep(0.8)


def settle_card(session: Session, width: int | None = None) -> dict:
    """The toolbar once its pages stopped moving."""
    if width is not None:
        session.wait_until(lambda: status(session)["toolbar"]["width"] == width, 10, "the card to reach its size")
    time.sleep(0.5)
    return status(session)["toolbar"]


def pixel(shot, x: int, y: int) -> np.ndarray:
    return shot.pixels[y, x, :3].astype(int)


def test_alt_s_opens_the_selector_with_the_toolbar_and_alt_s_closes_it(request, start):
    session, _ = start()
    blank = session.settled().pixels.copy()
    assert not status(session)["opened"]
    open_tool(session)
    state = status(session)
    assert state["state"] == "selecting" and state["kind"] == "screenshot" and state["target"] == "region"
    assert (state["region"]["x"], state["region"]["y"], state["region"]["width"], state["region"]["height"]) == REGION
    shot = session.screenshot("open")
    flat = request.config.getoption("--renderer") == "software"
    outside = pixel(shot, 60, 60)
    was = blank[60, 60, :3].astype(int)
    if flat:
        # The flat palette's shade is opaque: the colour of black at 53 % over a grey of 0.2, whatever is behind it.
        assert np.abs(outside - 24).max() <= 4, outside
    else:
        # Black at 53 %: what is behind is kept at 47 %.
        assert np.abs(outside - np.round(was * 0.467)).max() <= 6, (outside, was)
    assert np.abs(pixel(shot, 900, 500) - blank[500, 900, :3].astype(int)).max() <= 6, "the region is not shaded"
    assert np.abs(pixel(shot, REGION[0], 400) - WHITE).max() <= 12, (
        "the border is a white line on the region's left edge"
    )
    card = state["toolbar"]
    assert (card["x"], card["y"], card["width"], card["height"]) == CARD
    assert pixel(shot, 810, 900).max() < 90, "the toolbar is a dark card"
    session.key("Alt_L", "s", settle=0.6)
    assert not status(session)["opened"]
    after = session.settled().pixels
    assert np.abs(after.astype(int) - blank.astype(int)).max() <= 6, "the desktop is back as it was"


def test_escape_goes_back_from_the_settings_and_then_closes(start):
    session, _ = start()
    open_tool(session)
    # The settings toggle is the right one of the two 36 px buttons at the end of the second row.
    session.click(1086, 1016)
    session.wait_until(lambda: status(session)["optionsOpen"], 10, "the settings page")
    card = settle_card(session, 360)
    assert card["width"] == 360 and 440 <= card["height"] <= 470, card
    assert card["y"] + card["height"] == 1080 - 24, "the card ends 24 px above the bottom"
    session.screenshot("settings")
    session.key("Escape", settle=0.5)
    state = status(session)
    assert state["opened"] and not state["optionsOpen"], "Escape goes back to the toolbar first"
    settle_card(session, 320)
    session.key("Escape", settle=0.6)
    assert not status(session)["opened"]


def test_the_region_is_drawn_moved_and_resized_with_the_pointer(start):
    session, _ = start()
    open_tool(session)
    session.drag((100, 100), (500, 400))
    time.sleep(0.4)
    region = status(session)["region"]
    assert (region["x"], region["y"], region["width"], region["height"]) == (100, 100, 400, 300), region
    session.drag((300, 250), (350, 280))
    time.sleep(0.4)
    region = status(session)["region"]
    assert (region["x"], region["y"], region["width"], region["height"]) == (150, 130, 400, 300), region
    # The bottom right corner is a handle: it moves only that corner.
    session.drag((550, 430), (600, 480))
    time.sleep(0.4)
    region = status(session)["region"]
    assert (region["x"], region["y"], region["width"], region["height"]) == (150, 130, 450, 350), region
    shot = session.screenshot("moved")
    assert np.abs(pixel(shot, 150, 300) - WHITE).max() <= 12
    session.key("Right", settle=0.3)
    session.key_down("Shift_L")
    session.key_tap("Down")
    session.key_up("Shift_L")
    time.sleep(0.3)
    region = status(session)["region"]
    assert (region["x"], region["y"]) == (151, 140), "the arrows nudge by 1 px, and by 10 with Shift"


def test_a_press_on_the_selector_dims_the_toolbar_and_it_comes_back(start):
    session, _ = start()
    open_tool(session)
    session.move(100, 100)
    session.press(settle=0.5)
    state = status(session)
    assert state["dragging"] and state["dimmed"]
    session.release(settle=0.6)
    state = status(session)
    assert not state["dragging"] and not state["dimmed"]


def test_the_toolbar_is_dragged_by_its_background_and_stays_inside_the_output(start):
    session, _ = start()
    open_tool(session)
    session.drag((960, 1048), (1060, 948))
    time.sleep(0.6)
    card = status(session)["toolbar"]
    assert abs(card["x"] - 900) <= 2 and abs(card["y"] - 780) <= 2, card
    session.drag((1000, 785), (5000, 5000), steps=4)
    time.sleep(0.6)
    card = status(session)["toolbar"]
    assert card["x"] == 1920 - 344 and card["y"] == 1080 - 200, "held 24 px inside the output"


def test_a_choice_of_mode_and_pointer_is_kept_in_the_preferences(start):
    session, settings = start()
    open_tool(session)
    session.click(871, 1016)
    time.sleep(0.5)
    assert status(session)["kind"] == "recording"
    session.click(1046, 1016)
    time.sleep(0.5)
    session.click(960, 936)
    time.sleep(0.5)
    state = status(session)
    assert state["target"] == "screen"
    text = settings.read_text()
    assert "kind=recording" in text and "cursor=true" in text and "target=screen" in text, text
    session.key("Escape", settle=0.5)
    assert not status(session)["opened"]


def test_the_shutter_is_off_and_the_line_at_the_top_says_why(start):
    session, _ = start()
    open_tool(session)
    state = status(session)
    assert not state["ready"]
    assert "cannot capture" in state["message"]
    session.click(960, 1016)
    time.sleep(0.4)
    session.key("Return", settle=0.4)
    state = status(session)
    assert state["opened"] and state["state"] == "selecting", "nothing is taken"
    shot = session.screenshot("no-preview")
    top = shot.pixels[40:70, 700:1220, :3].astype(int)
    assert top.max() > 200, "the message is drawn at the top"


def test_the_close_button_closes_the_tool(start):
    session, _ = start()
    open_tool(session)
    session.click(CARD[0] + CARD[2], CARD[1])
    time.sleep(0.6)
    assert not status(session)["opened"]


def test_the_window_target_chooses_the_window_under_the_pointer(start):
    session, _ = start()
    client = session.launch(["foot", "-T", "capture-target", "-a", "capture-target"], title="capture-target")
    session.wait_focused(client)
    open_tool(session)
    session.click(1059, 936)
    time.sleep(0.5)
    assert status(session)["target"] == "window"
    window = next(w for w in session.windows() if w.get("title") == "capture-target")
    x = int(window["x"] + window["width"] / 2)
    y = int(window["y"] + window["height"] / 2)
    session.move(x, y, settle=0.5)
    assert status(session)["window"] is not None, "the window under the pointer is chosen"
    shot = session.screenshot("window")
    assert shot.pixels[:, :, :3].max() > 0
    session.key("Tab", settle=0.4)
    assert status(session)["window"] is not None
