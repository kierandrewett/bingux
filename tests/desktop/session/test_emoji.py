"""The emoji picker plugin in a real Gnoblin session (design/surfaces/emoji.md).

Each test starts its own headless Gnoblin with only the `emoji` plugin, the virtual keyboard and the virtual pointer, and a private
state directory. The card is read from screenshots (where it is and how big) and from the plugin's `emoji::status` export (what the
model holds), and what it keeps is read from the files.

The glyphs of the grid need a colour emoji font in the session. The grid is drawn with the system's `Noto Color Emoji`, in whichever
build the system has (bitmap `CBDT`, or vector `COLRv1`): `test_the_grid_draws_colour_glyphs` runs with the system's font and, when
`BINGUX_TEST_COLRV1_FONT` names a COLRv1 build of it, again with that file as the only `Noto Color Emoji` of the session.

Differences from the QML shell that remain, each with its reason:

* A choice is typed into the app that had the keyboard before the picker, by the compositor (`Seat.commit_text`), once the compositor says
  that app's text field is enabled again; the QML's two-step insertion (choose, then press the shortcut again in the field) is one step
  here (design/surfaces/emoji.md, "Insertion"). Real GTK 4 and foot windows, and the test client's field, receive it.
* The tone button's and the categories' tooltips are drawn inside the card, below the control; the QML's are popups outside the card.
* The card's corners and outlines are node effects, so their anti-aliasing differs from Qt's by a few levels at the corners.
"""

from __future__ import annotations

import json
import os
import time
from pathlib import Path

import numpy as np
import pytest
from bxdesktop import Session
from bxdesktop.kdl import SessionConfig, native_plugin

pytestmark = pytest.mark.needs_gnoblin

CARD = (440, 408)
ENTRY = Path(__file__).resolve().parents[1] / "clients" / "gtk_entry.py"
# What the card keeps from the caret's line, and how far left of the caret its edge starts (`EmojiPicker.qml`, `PopupPlacement.js`).
CARET_GAP = 12
CARET_LEAD = 24
COLRV1_FONT = os.environ.get("BINGUX_TEST_COLRV1_FONT")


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

    def start(name: str = "", colrv1_font: Path | None = None) -> tuple[Session, Path]:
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
        if colrv1_font is not None:
            only_this_emoji_font(session, colrv1_font)
        session.start()
        session.wait_until(lambda: plugin_state(session) == "running", 30, "the emoji plugin to run")
        use_1080p(session)
        return session, session.root / "home" / ".local" / "state" / "bingux" / "emoji"

    yield start
    for session in sessions:
        session.stop()
        session.assert_ended()


def only_this_emoji_font(session: Session, font: Path) -> None:
    """Makes `font` the only `Noto Color Emoji` the session's fontconfig finds: it is in the session's own fonts, and the system's
    file of that name is rejected. The files go in the session's home before it starts."""
    session.home_files[".local/share/fonts/Noto-Color-Emoji-test.ttf"] = font.read_bytes()
    session.home_files[".config/fontconfig/fonts.conf"] = (
        '<?xml version="1.0"?>\n<!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">\n<fontconfig>\n'
        "  <selectfont><rejectfont><glob>*/NotoColorEmoji.ttf</glob><glob>*/Noto-COLRv1.ttf</glob></rejectfont></selectfont>\n"
        "</fontconfig>\n"
    )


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


def test_a_choice_is_typed_into_the_focused_text_field_and_kept_in_the_recents(start, tools):
    session, state_dir = start()
    client = session.launch([str(tools["test_client"]), "textfield", "/tmp/typed.txt"], title="test-client")
    session.wait_focused(client)
    time.sleep(0.8)
    typed = session.root / "tmp" / "typed.txt"
    assert typed.read_text() == ""
    open_card(session)
    session.key("Right", settle=0.2)
    session.key("Return", settle=0.3)
    session.wait_until(lambda: typed.read_text() == "😃", 15, "the text field to receive the emoji")
    assert not status(session)["visible"], "the picker closes with the choice"
    assert json.loads((state_dir / "recent.json").read_text()) == ["😃"]
    # The text field has the keyboard back: a second choice goes the same way.
    open_card(session)
    session.key("Return", settle=0.3)
    session.wait_until(lambda: typed.read_text() == "😃😀", 15, "the second emoji")


def test_a_choice_with_no_text_field_says_so_in_a_notification(start, tools):
    session, state_dir = start()
    monitor = session.spawn(
        ["stdbuf", "-oL", "dbus-monitor", "--session", "interface='org.freedesktop.Notifications',member='Notify'"],
        name="dbus-monitor",
    )
    time.sleep(0.5)
    open_card(session)
    session.key("Return", settle=0.3)
    session.wait_until(
        lambda: "Could not insert emoji" in monitor.log.read_text(errors="replace"),
        20,
        "the notification of the failed insertion",
    )
    text = monitor.log.read_text(errors="replace")
    assert "No text field has the keyboard" in text, text
    assert json.loads((state_dir / "recent.json").read_text()) == ["😀"], "the choice is a recent all the same"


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


def saturated_pixels(shot, box: tuple[int, int, int, int]) -> int:
    """How many pixels of `box` (left, top, right, bottom) are far from grey: what a colour glyph has and a mono one has not."""
    left, top, right, bottom = box
    area = shot.pixels[top:bottom, left:right, :3].astype(np.int16)
    return int(((area.max(axis=-1) - area.min(axis=-1)) > 60).sum())


@pytest.mark.parametrize("font", ["system", "colrv1"])
def test_the_grid_draws_colour_glyphs(start, font):
    """The empty grid: the glyphs must be drawn whether the system's Noto Color Emoji is the bitmap build or the vector one."""
    if font == "colrv1":
        if not COLRV1_FONT or not Path(COLRV1_FONT).is_file():
            pytest.skip("BINGUX_TEST_COLRV1_FONT does not name a COLRv1 build of Noto Color Emoji")
        session, _ = start(colrv1_font=Path(COLRV1_FONT))
    else:
        session, _ = start()
    open_card(session)
    shot = session.screenshot("grid")
    state = status(session)
    left, top = int(state["x"]), int(state["y"])
    # The rows under the first one: the first row holds the selected cell, which is tinted.
    box = (left + 16, top + 16 + 40 + 32 + 8 + 48 + 8, left + CARD[0] - 16, top + CARD[1] - 40)
    drawn = saturated_pixels(shot, box)
    assert drawn > 2000, f"only {drawn} coloured pixels in the grid with the {font} font: the emoji are not drawn"


def window_of(session: Session, client) -> dict:
    return next(w for w in session.windows() if w["id"] == client.window["id"])


def entry_client(session: Session, name: str, text: str, position: int, left: int = 60, top: int = 120):
    """A GTK window whose field starts as `text` with its caret at `position`; it keeps its text in `/tmp/NAME` of the session."""
    client = session.launch(
        ["python3", str(ENTRY), f"/tmp/{name}", text, str(position), str(left), str(top)],
        title="entry",
        env={"GDK_BACKEND": "wayland"},
    )
    session.wait_focused(client)
    time.sleep(0.8)
    return client


def test_a_choice_is_typed_at_the_caret_of_a_gtk_field(start):
    session, _ = start()
    written = session.root / "tmp" / "entry.txt"
    entry_client(session, "entry.txt", "ab", 1)
    assert written.read_text() == "ab|1"
    open_card(session)
    session.key("Return", settle=0.3)
    session.wait_until(lambda: written.read_text() == "a\U0001f600b|2", 20, "the emoji to be typed between a and b")
    assert not status(session)["visible"]


def test_the_card_sits_above_the_caret_and_follows_it(start):
    session, _ = start()
    # The field is low enough that the card fits above its line (a card of 408 and a gap of 12 above a caret at 521 is at 101).
    client = entry_client(session, "entry.txt", "text", 4, left=60, top=520)
    window = window_of(session, client)
    open_card(session)
    state = status(session)
    caret = state["caret"]
    assert caret is not None, "the focused field told the compositor where its caret is"
    # The caret is inside the field of the window.
    assert window["x"] + 60 <= caret["x"] <= window["x"] + window["width"] - 60, (caret, window)
    assert window["y"] + 520 <= caret["y"] <= window["y"] + window["height"], (caret, window)
    # The card is above the caret's line with the gap, its edge a lead to the left of the caret (`PopupPlacement.place`).
    assert abs(state["y"] + CARD[1] + CARET_GAP - caret["y"]) <= 1, (state, caret)
    assert abs(state["x"] - (caret["x"] - CARET_LEAD)) <= 1, (state, caret)
    session.key("Escape", settle=0.6)
    # The caret moves with the text: the card of the next opening is that far to the right.
    session.type("abcdef", settle=0.5)
    open_card(session)
    moved = status(session)
    assert moved["caret"]["x"] > caret["x"] + 20, (moved["caret"], caret)
    assert abs(moved["x"] - (moved["caret"]["x"] - CARET_LEAD)) <= 1, moved


def test_the_card_sits_at_the_caret_of_a_field_in_a_gtk_popover(start):
    """A field in a popup that grabbed the keyboard has a caret like a window's field, so the card needs no case for it."""
    session, _ = start()
    client = session.launch(
        ["python3", str(ENTRY), "/tmp/popover.txt", "", "0", "60", "40", "popover"],
        title="entry",
        env={"GDK_BACKEND": "wayland"},
    )
    session.wait_focused(client)
    # The popover opens half a second after the window and takes the keyboard.
    time.sleep(2.5)
    window = window_of(session, client)
    # A first key makes the popover take the keyboard, and the file of its field says it did (the window's own field has another).
    session.type("x", settle=0.5)
    popover_text = session.root / "tmp" / "popover.txt.popover"
    got = popover_text.read_text() if popover_text.exists() else None
    assert got == "x|1", f"the popover's field holds {got!r} after a key; windows: {session.windows()}"
    open_card(session)
    state = status(session)
    caret = state["caret"]
    assert caret is not None, (
        "the field of the popover told the compositor where its caret is, and the compositor placed it"
    )
    # The caret is in the layout, inside the window's width, below the window's first field.
    assert window["x"] <= caret["x"] <= window["x"] + window["width"], (caret, window)
    assert window["y"] + 40 < caret["y"] < window["y"] + window["height"] + 200, (caret, window)
    # The card's edge is a lead left of the caret, kept 8 px inside the output.
    assert abs(state["x"] - max(8, caret["x"] - CARET_LEAD)) <= 1, (state, caret)


def test_a_card_for_a_field_with_no_caret_opens_at_the_resting_place(start, tools):
    session, _ = start()
    client = session.launch([str(tools["test_client"]), "textfield", "/tmp/typed.txt"], title="test-client")
    session.wait_focused(client)
    time.sleep(0.8)
    open_card(session)
    state = status(session)
    assert state["caret"] is None
    assert (state["x"], state["y"]) == (740, 215)


def test_a_choice_is_typed_into_foot(start):
    session, _ = start()
    line = session.root / "tmp" / "foot.txt"
    client = session.launch(
        ["foot", "-T", "footfield", "-e", "sh", "-c", 'IFS= read -r line; printf %s "$line" > /tmp/foot.txt; sleep 30'],
        title="footfield",
    )
    session.wait_focused(client)
    time.sleep(1.0)
    open_card(session)
    session.key("Return", settle=0.3)
    session.wait_until(
        lambda: not status(session)["typing"] and not status(session)["visible"], 20, "the choice to be typed"
    )
    time.sleep(0.5)
    session.key("Return", settle=0.5)
    session.wait_until(lambda: line.exists() and line.read_text() == "\U0001f600", 15, "the line the terminal read")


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
