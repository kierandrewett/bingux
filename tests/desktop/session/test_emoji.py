"""The emoji picker plugin in a real Gnoblin session (design/surfaces/emoji.md).

Each test starts its own headless Gnoblin with only the `emoji` plugin, the virtual keyboard and the virtual pointer, and a private
state directory. The card is read from screenshots (where it is and how big) and from the plugin's `emoji::status` export (what the
model holds), and what it keeps is read from the files.

The glyphs of the grid need a colour emoji font in the session; the checks that read pixels do not read the glyphs.

Differences from the QML shell that remain, each with its reason:

* A choice is typed as the QML typed it, in two steps (`EmojiPicker.qml:225-231`): the card closes and a notice asks for the
  shortcut again; the second press types the choice into the app that had the keyboard, by `bingux-shell-client insert-text`, an
  input method for as long as it takes (design/surfaces/emoji.md, "Insertion"). The test client's text field is what receives it.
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

CARD = (440, 408)


@pytest.fixture
def emoji_binary(plugin_stack):
    binary = plugin_stack.shell_plugin("bingux-shell-emoji")
    if binary is None:
        pytest.skip(
            "bingux-shell-emoji is not built: `cargo build --manifest-path shell/Cargo.toml` and set BINGUX_SHELL_TARGET"
        )
    return binary


@pytest.fixture(scope="session")
def tools(plugin_stack):
    """The worker that types and the test client with a text field."""
    client = plugin_stack.shell_binary("bingux-shell-client")
    test_client = plugin_stack.shell_binary("bingux-test-client")
    if client is None or test_client is None:
        pytest.skip(
            "bingux-shell-client and bingux-test-client are not built: `cargo build --manifest-path shell/Cargo.toml`"
        )
    return {"client": client, "test_client": test_client}


@pytest.fixture
def start(request, plugin_stack, artifact_root, emoji_binary, tools, tmp_path):
    sessions: list[Session] = []

    def start(name: str = "") -> tuple[Session, Path]:
        config = SessionConfig(
            renderer=request.config.getoption("--renderer"),
            plugins=(native_plugin("emoji", emoji_binary),),
        )
        label = f"emoji-{request.node.name}{name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            env={"BINGUX_SHELL_CLIENT": str(tools["client"])},
        )
        sessions.append(session)
        session.start()
        session.wait_until(lambda: plugin_state(session) == "running", 30, "the emoji plugin to run")
        use_1080p(session)
        return session, session.root / "home" / ".local" / "state" / "bingux" / "emoji"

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
    return next((row for row in rows if row["name"] == "emoji"), {}).get("state")


def status(session: Session) -> dict:
    """What `emoji::status` answers: JSON with `visible`, `count`, `results`, `query`, `selected`, `error`, `tone` and the card."""
    answer = session.gnoblinctl("--json", "plugin", "call", "emoji::status").strip()

    def find(value):
        if isinstance(value, str):
            try:
                return find(json.loads(value))
            except ValueError:
                return None
        if isinstance(value, dict):
            if "visible" in value:
                return value
            for inner in value.values():
                found = find(inner)
                if found is not None:
                    return found
        return None

    found = find(answer)
    assert found is not None, f"emoji::status answered {answer!r}"
    return found


def changed_box(before: np.ndarray, after: np.ndarray, tolerance: int = 6) -> tuple[int, int, int, int] | None:
    difference = np.abs(before[..., :3].astype(np.int16) - after[..., :3].astype(np.int16)).max(axis=-1) > tolerance
    rows, columns = np.where(difference)
    if rows.size == 0:
        return None
    return int(columns.min()), int(rows.min()), int(columns.max()) + 1, int(rows.max()) + 1


def open_card(session: Session) -> None:
    session.gnoblinctl("plugin", "call", "emoji::open")
    session.wait_until(lambda: status(session)["visible"], 10, "the card to open")
    time.sleep(0.6)


def test_the_card_opens_at_740_215_and_is_440_by_408_on_1080p(start):
    session, _ = start()
    blank = session.settled().pixels.copy()
    open_card(session)
    shot = session.screenshot("card")
    box = changed_box(blank, shot.pixels)
    assert box is not None
    # The outline just outside the card is one pixel past its edge.
    assert abs(box[0] - 739) <= 2 and abs(box[1] - 214) <= 2, box
    assert abs((box[2] - box[0]) - (CARD[0] + 2)) <= 3 and abs((box[3] - box[1]) - (CARD[1] + 2)) <= 3, box
    state = status(session)
    assert (state["x"], state["y"], state["width"], state["height"]) == (740, 215, 440, 408)
    assert state["count"] == 1914


def test_typing_searches_and_the_arrows_move_the_choice_not_the_caret(start):
    session, _ = start()
    open_card(session)
    session.type("smile")
    time.sleep(0.4)
    state = status(session)
    assert state["query"] == "smile"
    assert state["results"] == 1
    for _ in range(5):
        session.key("BackSpace", settle=0.3)
    first = status(session)["selected"]
    session.key("Right", settle=0.3)
    second = status(session)["selected"]
    assert first != second, "Right moves the choice"
    session.key("Down", settle=0.3)
    session.key("Left", settle=0.3)
    assert status(session)["selected"] != second


def test_escape_closes_and_the_shortcut_toggles(start):
    session, _ = start()
    blank = session.settled().pixels.copy()
    open_card(session)
    session.key("Escape", settle=0.8)
    assert not status(session)["visible"]
    assert changed_box(blank, session.capture().pixels) is None, "the card is gone"
    session.key("Super_L", "period", settle=0.8)
    assert status(session)["visible"]
    session.key("Super_L", "period", settle=0.8)
    assert not status(session)["visible"]


def notices(session: Session):
    """A monitor of the notices sent over the session bus."""
    monitor = session.spawn(
        ["stdbuf", "-oL", "dbus-monitor", "--session", "interface='org.freedesktop.Notifications',member='Notify'"],
        name="dbus-monitor",
    )
    time.sleep(0.5)
    return monitor


def test_a_choice_is_typed_by_the_second_press_of_the_shortcut_and_kept_in_the_recents(start, tools):
    session, state_dir = start()
    monitor = notices(session)
    client = session.launch([str(tools["test_client"]), "textfield", "/tmp/typed.txt"], title="test-client")
    session.wait_focused(client)
    time.sleep(0.8)
    typed = session.root / "tmp" / "typed.txt"
    assert typed.read_text() == ""
    open_card(session)
    session.key("Right", settle=0.2)
    session.key("Return", settle=0.3)
    session.wait_until(
        lambda: "Press Super+. again" in monitor.log.read_text(errors="replace"),
        15,
        "the notice that asks for the shortcut again",
    )
    assert not status(session)["visible"], "the card closes with the choice"
    time.sleep(1.0)
    assert typed.read_text() == "", "nothing is typed by the choice alone"
    assert json.loads((state_dir / "recent.json").read_text()) == ["😃"]
    session.key("Super_L", "period", settle=0.5)
    session.wait_until(lambda: typed.read_text() == "😃", 15, "the text field to receive the emoji")
    assert not status(session)["visible"], "the second press types and does not open the card"
    session.wait_until(
        lambda: "Emoji inserted" in monitor.log.read_text(errors="replace"), 15, "the notice that it went in"
    )
    # Nothing waits now: the shortcut opens the card, and a second choice goes the same way.
    open_card(session)
    session.key("Return", settle=0.3)
    session.wait_until(lambda: not status(session)["visible"], 10, "the card to close")
    session.key("Super_L", "period", settle=0.5)
    session.wait_until(lambda: typed.read_text() == "😃😀", 15, "the second emoji")


def test_a_choice_with_no_text_field_says_so_when_it_is_inserted_and_stays_to_try_again(start, tools):
    session, state_dir = start()
    monitor = notices(session)
    open_card(session)
    session.key("Return", settle=0.3)
    session.wait_until(lambda: "Press Super+. again" in monitor.log.read_text(errors="replace"), 15, "the first notice")
    session.key("Super_L", "period", settle=0.5)
    session.wait_until(
        lambda: "Could not insert emoji" in monitor.log.read_text(errors="replace"),
        20,
        "the notification of the failed insertion",
    )
    text = monitor.log.read_text(errors="replace")
    assert "focus a text field" in text, text
    assert json.loads((state_dir / "recent.json").read_text()) == ["😀"], "the choice is a recent all the same"
    client = session.launch([str(tools["test_client"]), "textfield", "/tmp/typed.txt"], title="test-client")
    session.wait_focused(client)
    time.sleep(0.8)
    session.key("Super_L", "period", settle=0.5)
    typed = session.root / "tmp" / "typed.txt"
    session.wait_until(lambda: typed.read_text() == "😀", 15, "the choice that stayed, typed at the next press")


def test_the_tone_button_shows_its_tooltip_while_the_pointer_rests_on_it(start):
    """`EmojiPicker.qml:566-570`: `ShellTooltip { text: "Skin tone" }`. The 500 ms of rest is counted in frames by the ui crate's
    `the_emoji_tone_buttons_tip_shows_after_500_ms_of_rest_and_not_while_the_row_is_open`; here the pointer reaches the plugin's card and
    the bubble is drawn, however long the machine takes."""
    session, _ = start()
    open_card(session)
    session.move(1200, 100)
    time.sleep(0.8)
    away = session.capture().pixels.copy()
    session.move(1144, 251)

    def bubble():
        box = changed_box(away, session.capture().pixels)
        return box is not None and (box[2] - box[0] > 60 or box[3] - box[1] > 60)

    session.wait_until(bubble, 10, "a bubble larger than the 40 px button to be drawn over the tone button")


def test_the_tone_row_and_its_choice_are_kept(start):
    session, state_dir = start()
    open_card(session)
    session.key("Tab", settle=0.3)
    session.key("Return", settle=0.4)
    session.screenshot("tone-row")
    session.key("Right", settle=0.2)
    session.key("Right", settle=0.2)
    session.key("Return", settle=0.5)
    assert (state_dir / "skin-tone.json").read_text().strip() == "2"
    assert status(session)["visible"], "the card stays when a tone is chosen"
    assert status(session)["tone"] == 2
    session.key("Escape", settle=0.5)
