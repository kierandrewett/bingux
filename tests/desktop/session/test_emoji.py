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
from bxdesktop import Session, imaging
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


# What the card is made of, in the card's own pixels: 16 px of padding, the field and the tone button (40), 8 px, the categories
# (32), 8 px, the grid (to the footer's line), the footer (`design/surfaces/emoji.md`, "Card").
PAD = 16
GRID_TOP = PAD + 40 + 8 + 32 + 8
GRID_BOTTOM = CARD[1] - PAD - 8 - 16
ROW_LEFT = CARD[0] - PAD - 238
ROW_TOP = PAD + 40 + 4
ROW = (238, 50)
TONE_BUTTON = (CARD[0] - PAD - 20, PAD + 20)


def apply_scale(session: Session, scale: int) -> None:
    """The output at `scale`: 2 is 2560 by 1440 physical, the 1280 by 720 of logical pixels a 4K screen at 2x gives the card room."""
    if scale == 1:
        return
    output = session._objects("output")[0]["id"]
    session.gnoblinctl("output", "call", str(output), "apply", "mode=2560x1440@60.000", f"scale={scale}")
    session.relayout()
    time.sleep(1.0)


def card_at(session: Session) -> tuple[int, int]:
    state = status(session)
    return int(state["x"]), int(state["y"])


def region(shot, box: tuple[int, int, int, int], scale: int = 1) -> np.ndarray:
    left, top, right, bottom = (value * scale for value in box)
    return shot.pixels[top:bottom, left:right, :3]


def grid_box(card: tuple[int, int]) -> tuple[int, int, int, int]:
    return card[0] + PAD, card[1] + GRID_TOP, card[0] + CARD[0] - PAD, card[1] + GRID_BOTTOM


@pytest.mark.parametrize("scale", [1, 2])
def test_the_wheel_scrolls_the_grid(start, scale):
    """The pointer over the grid and the wheel turned: the grid moves, and turned back it is where it was."""
    session, _ = start(f"-{scale}x")
    apply_scale(session, scale)
    open_card(session)
    card = card_at(session)
    box = grid_box(card)
    centre = ((box[0] + box[2]) // 2, (box[1] + box[3]) // 2)
    session.move(*centre, settle=0.3)
    rest = session.screenshot("grid-rest")
    before = region(rest, box, scale).astype(np.int16)
    session.scroll(3, settle=0.8)
    scrolled = session.screenshot("grid-scrolled")
    after = region(scrolled, box, scale).astype(np.int16)
    moved = float((np.abs(before - after).max(axis=-1) > 24).mean())
    assert moved > 0.1, f"the wheel moved only {moved:.1%} of the grid: it does not scroll"
    # The category strip is not what scrolls (the field is left out: its caret blinks).
    head = (card[0], card[1] + PAD + 48, card[0] + CARD[0], card[1] + GRID_TOP - 8)
    assert (
        np.abs(region(rest, head, scale).astype(np.int16) - region(scrolled, head, scale).astype(np.int16)).max() < 40
    )
    session.scroll(-3, settle=0.8)
    # The pointer chooses the tile under it when it moves, not when the grid moves under it: touch it again, and let the bar fade.
    session.move(centre[0] + 1, centre[1], settle=0.2)
    session.move(*centre, settle=1.8)
    back = region(session.screenshot("grid-back"), box, scale).astype(np.int16)
    assert float((np.abs(before - back).max(axis=-1) > 24).mean()) < 0.02, "the grid returns to the top"


@pytest.mark.parametrize("scale", [1, 2])
def test_the_wheel_runs_the_grid_down_to_its_last_row_and_stops(start, scale):
    session, _ = start(f"-{scale}x")
    apply_scale(session, scale)
    open_card(session)
    card = card_at(session)
    box = grid_box(card)
    session.move((box[0] + box[2]) // 2, (box[1] + box[3]) // 2, settle=0.3)
    rest = region(session.capture(), box, scale).astype(np.int16)
    # 1,914 emoji in rows of 8 are 240 rows of 48 px: the wheel gets to the end in a few dozen runs of 60 notches, and there the
    # grid stops moving.
    previous = None
    for _ in range(40):
        session.scroll(60, settle=0.5)
        now = region(session.capture(), box, scale).astype(np.int16)
        if previous is not None and np.abs(now - previous).max() < 6:
            break
        previous = now
    else:
        pytest.fail("the grid never came to rest at its end")
    session.screenshot("grid-end")
    assert float((np.abs(now - rest).max(axis=-1) > 24).mean()) > 0.1, "the grid is no longer at its top"
    session.scroll(60, settle=0.6)
    last = region(session.capture(), box, scale).astype(np.int16)
    assert np.abs(last - now).max() < 6, "the end does not move on"
    for _ in range(40):
        session.scroll(-60, settle=0.4)
    top = region(session.capture(), box, scale).astype(np.int16)
    assert float((np.abs(top - rest).max(axis=-1) > 24).mean()) < 0.02, "the wheel brings it back to the top"


def test_the_keys_bring_the_choice_into_view(start):
    """Down from the field moves the choice a row at a time; past the last visible row the grid scrolls to it."""
    session, _ = start()
    open_card(session)
    card = card_at(session)
    box = grid_box(card)
    rest = region(session.screenshot("keys-rest"), box).astype(np.int16)
    first = status(session)["selected"]
    assert first, "a choice is made at first"
    for _ in range(9):
        session.key("Down", settle=0.25)
    time.sleep(0.5)
    after = region(session.screenshot("keys-after"), box).astype(np.int16)
    assert float((np.abs(rest - after).max(axis=-1) > 24).mean()) > 0.1, "nine rows down, and the grid did not scroll"
    # `selected` is the emoji itself; nine rows of eight on, it is another one, and the model has that many results.
    assert status(session)["selected"] != first, "the choice moved nine rows"
    assert status(session)["results"] > 72


def row_card_mask(scale: int = 1) -> np.ndarray:
    """The part of the tone row that is its card: the padding all round and the 2 px gaps, without the six tone buttons (their fills
    fade in and out with the pointer and the keyboard, which is not the row appearing or going) and without the grid's scroll bar,
    whose thumb shows at the row's bottom right corner while the bar is up and is gone a moment later, row or no row."""
    mask = np.ones((ROW[1] * scale, ROW[0] * scale), dtype=bool)
    for index in range(6):
        left = (6 + index * 38) * scale
        mask[6 * scale : 44 * scale, left : left + 36 * scale] = False
    mask[44 * scale :, 228 * scale :] = False
    return mask


def keep(session: Session, name: str, pixels: np.ndarray) -> None:
    """Writes `pixels` (a crop of a frame) to the artefacts, for a failure to be looked at."""
    path = session.artefacts / "failures"
    path.mkdir(exist_ok=True)
    imaging.Image.fromarray(np.clip(pixels, 0, 255).astype(np.uint8)).save(path / f"{name}.png")


def tone_row_pixels(shot, card: tuple[int, int], scale: int = 1) -> np.ndarray:
    return region(
        shot, (card[0] + ROW_LEFT, card[1] + ROW_TOP, card[0] + ROW_LEFT + ROW[0], card[1] + ROW_TOP + ROW[1]), scale
    )


@pytest.mark.parametrize("scale", [1, 2])
def test_the_tone_row_is_a_card_with_a_background_of_its_own(start, scale):
    """Open with the pointer: the row's padding and the gaps between the tones show no glyph of what is under the row."""
    session, _ = start(f"-{scale}x")
    apply_scale(session, scale)
    open_card(session)
    card = card_at(session)
    session.click(card[0] + TONE_BUTTON[0], card[1] + TONE_BUTTON[1], settle=0.8)
    shot = session.screenshot("tone-row")
    row = tone_row_pixels(shot, card, scale).astype(np.int16)
    spread = row.max(axis=-1) - row.min(axis=-1)
    # Everything of the row that is not a tone: 6 px of padding all round and the 2 px gaps.
    coloured = int(((spread > 48) & row_card_mask(scale)).sum())
    assert coloured == 0, f"{coloured} coloured pixels in the row's padding: what is behind the row shows through"


@pytest.mark.parametrize("scale", [1, 2])
def test_a_press_on_the_tone_button_that_is_open_never_draws_the_row_away(start, scale):
    """The press that opens the row and the press that finds it open: no frame of the recording has the row gone and back."""
    session, _ = start(f"-{scale}x")
    apply_scale(session, scale)
    open_card(session)
    card = card_at(session)
    button = (card[0] + TONE_BUTTON[0], card[1] + TONE_BUTTON[1])
    session.click(*button, settle=0.8)
    opened = tone_row_pixels(session.capture(), card, scale).astype(np.int16)
    recorder = session.frame_recorder()
    recorder.start()
    session.click(*button, settle=0.8)
    frames = recorder.stop()
    assert len(frames) >= 1
    mask = row_card_mask(scale)
    for index, frame in enumerate(frames):
        pixels = tone_row_pixels(frame.shot, card, scale).astype(np.int16)
        worst = int(np.abs(pixels - opened)[mask].max())
        if worst >= 40:
            keep(session, "row-opened", opened)
            keep(session, f"row-frame-{index}", pixels)
        assert worst < 40, f"frame {index} of {len(frames)} of the second press drew the row away: {worst}"
    # A press on the grid closes it.
    session.click(card[0] + CARD[0] // 2, card[1] + GRID_TOP + 120, settle=0.8)
    closed = tone_row_pixels(session.capture(), card, scale).astype(np.int16)
    assert np.abs(closed - opened).max() > 40, "a press outside closes the row"


def test_the_tone_row_is_reached_and_left_with_the_keys(start):
    session, state_dir = start()
    open_card(session)
    card = card_at(session)
    session.key("Tab", settle=0.3)
    session.key("Return", settle=0.5)
    opened = tone_row_pixels(session.screenshot("tone-keys"), card).astype(np.int16)
    session.key("Right", settle=0.3)
    session.key("Escape", settle=0.6)
    assert status(session)["visible"], "Escape closes the row and not the card"
    closed = tone_row_pixels(session.capture(), card).astype(np.int16)
    assert np.abs(closed - opened).max() > 40, "the row is gone"


SKIP_COLUMN = 56


def grid_shift(frame: np.ndarray, before: np.ndarray, most: int) -> int:
    """How many pixel rows the grid has moved up in `frame`: the shift of `before` (the grid at rest) that fits it best. The first
    column of cells is left out: the choice, which moves with the keys, is highlighted there."""
    height = before.shape[0]
    frame, before = frame[:, SKIP_COLUMN:], before[:, SKIP_COLUMN:]
    errors = [np.abs(frame[: height - dy] - before[dy:]).mean() for dy in range(min(most, height - 24) + 1)]
    return int(np.argmin(errors))


def grid_pixels(shot, box: tuple[int, int, int, int], scale: int = 1) -> np.ndarray:
    """The grid's pixels of `shot`, one in `scale` each way: the shifts are measured in logical pixels, and a search over the
    physical pixels at 2x would be four times the work for no more to say."""
    return region(shot, box, scale)[::scale, ::scale].astype(np.int16)


def frames_of_the_grid(
    session: Session, box: tuple[int, int, int, int], act, scale: int = 1
) -> list[tuple[float, np.ndarray]]:
    """What the grid shows in each frame the compositor presents while `act()` runs, with the time the frame was presented."""
    recorder = session.frame_recorder()
    recorder.start()
    act()
    time.sleep(0.5)
    return [(frame.end, grid_pixels(frame.shot, box, scale)) for frame in recorder.stop()]


@pytest.mark.parametrize("scale", [1, 2])
def test_a_key_glides_the_grid_over_140_ms(request, start, scale):
    """`EmojiPicker.qml:309-333`: the row the choice moved to comes into view over 140 ms, out cubic: some frame has the grid part of the
    way, no frame moves it back, and it is at rest within the 140 ms (a few frames' grace) of the first frame that moved. The software
    renderer is reduced motion (the flat palette): there the row is in view at once, and no frame has it part of the way."""
    jumps = request.config.getoption("--renderer") == "software"
    session, _ = start(f"-{scale}x")
    apply_scale(session, scale)
    open_card(session)
    card = card_at(session)
    box = grid_box(card)
    # The pointer is left alone: it would choose a tile where it stands. Rows 0 to 4 are whole in the grid; the fifth key brings row 5
    # in, a little under half a row up.
    for _ in range(4):
        session.key("Down", settle=0.3)
    seen = None
    for attempt in range(4):
        before_shot = session.screenshot(f"glide-before-{attempt}")
        before = grid_pixels(before_shot, box, scale)
        frames = frames_of_the_grid(session, box, lambda: session.key("Down", settle=0.1), scale)
        after_shot = session.screenshot(f"glide-after-{attempt}")
        after = grid_pixels(after_shot, box, scale)
        total = grid_shift(after, before, 60)
        assert total >= 8, (
            f"the grid moved only {total} px: row 5 was not brought into view ({status(session)['selected']})"
        )
        shifts = [(at, grid_shift(frame, before, total + 4)) for at, frame in frames]
        moving = [at for at, shift in shifts if shift > 0]
        assert moving, "no frame of the recording shows the grid moving"
        steps = [shift for _, shift in shifts]
        assert all(b >= a - 1 for a, b in zip(steps, steps[1:])), f"the grid moved back: {steps}"
        assert steps[-1] >= total - 1
        part_way = any(1 < shift < total - 1 for _, shift in shifts)
        if jumps:
            assert not part_way, f"reduced motion, and a frame has the grid part of the way: {steps}"
            return
        if part_way:
            seen = (shifts, moving, total)
            break
        # Back up for another go (the motion is quicker than the frames of a loaded machine): five keys up take the choice to the
        # first row and the grid to the top, four down bring it back to the row before the one that scrolls.
        for _ in range(5):
            session.key("Up", settle=0.3)
        time.sleep(0.5)
        for _ in range(4):
            session.key("Down", settle=0.3)
    assert seen is not None, "no frame ever showed the grid part of the way: it jumps instead of gliding"
    shifts, moving, total = seen
    done = min(at for at, shift in shifts if shift >= total - 1)
    assert done - moving[0] < 0.14 + 0.25, f"the grid took {done - moving[0]:.3f} s to arrive"


@pytest.mark.parametrize("scale", [1, 2])
def test_keys_pressed_in_a_run_carry_the_grid_on_from_the_screen(start, scale):
    """Down four more times within a fifth of a second, from the fifth row: each key starts its glide where the grid is drawn, so no
    frame moves it back or by more than two rows, and the grid ends with the eighth row on show."""
    session, _ = start(f"-{scale}x")
    apply_scale(session, scale)
    open_card(session)
    card = card_at(session)
    box = grid_box(card)
    for _ in range(4):
        session.key("Down", settle=0.3)
    before = grid_pixels(session.capture(), box, scale)
    frames = frames_of_the_grid(session, box, lambda: [session.key("Down", settle=0.03) for _ in range(4)], scale)
    # Rows 5 to 8 come in: the grid moves 169 px in all (row 8's bottom, 432 px, less the 263 of the grid).
    steps = [grid_shift(frame, before, 400) for _, frame in frames]
    assert max(steps) > 120, f"four rows down moved the grid only {max(steps)} px: {steps}"
    assert all(b >= a - 1 for a, b in zip(steps, steps[1:])), f"a key sent the grid back: {steps}"
    assert all(b - a <= 96 for a, b in zip(steps, steps[1:])), f"a frame jumped the grid more than two rows: {steps}"
    assert status(session)["selected"], "the choice is made"


@pytest.mark.parametrize("scale", [1, 2])
def test_a_wheel_turned_while_a_key_glides_takes_the_grid_over_where_it_is(start, scale):
    session, _ = start(f"-{scale}x")
    apply_scale(session, scale)
    open_card(session)
    card = card_at(session)
    box = grid_box(card)
    # The pointer stands over the first column of cells: it chooses the tile there, and the keys move the choice down that column.
    session.move(box[0] + 20, (box[1] + box[3]) // 2, settle=0.3)
    before = grid_pixels(session.capture(), box, scale)

    def act() -> None:
        # The pointer chose row 2; six keys take the choice to row 8, which is 169 px of scroll.
        for _ in range(6):
            session.key("Down", settle=0.03)
        session.scroll(-2, settle=0.05)

    frames = frames_of_the_grid(session, box, act, scale)
    steps = [grid_shift(frame, before, 400) for _, frame in frames]
    assert max(steps) > 60, f"the grid never moved: {steps}"
    # The wheel's turn up takes the grid from where the glide had it: once it has turned back it goes up and stays up, and it ends
    # no further up than the wheel's own distance. A glide that restarted from rest would snap the grid to the top first (a frame at
    # 0) and then rise again. The frames of a loaded machine are 50 to 100 ms apart, so the step between two is not held to a size.
    peak = steps.index(max(steps))
    after = steps[peak:]
    assert all(b <= a + 2 for a, b in zip(after, after[1:])), (
        f"the grid went back down after the wheel took it: {steps}"
    )
    assert min(after) >= after[-1] - 8, f"the grid went past where the wheel left it: {steps}"


@pytest.mark.parametrize("scale", [1, 2])
def test_the_tone_row_never_shows_half_open_when_the_pointer_toggles_it_fast(start, scale):
    """Open, press outside, open, press outside, within a few frames each: every frame has the row drawn whole or not at all, and the
    last press says where it ends."""
    session, _ = start(f"-{scale}x")
    apply_scale(session, scale)
    open_card(session)
    card = card_at(session)
    button = (card[0] + TONE_BUTTON[0], card[1] + TONE_BUTTON[1])
    # A press outside the row that chooses nothing: the footer (a press on a tile would choose it and close the card).
    outside = (card[0] + CARD[0] // 2, card[1] + CARD[1] - PAD - 16)
    closed = tone_row_pixels(session.capture(), card, scale).astype(np.int16)
    session.click(*button, settle=0.8)
    opened = tone_row_pixels(session.capture(), card, scale).astype(np.int16)
    assert np.abs(opened - closed).max() > 40, "the row opens with the button"
    session.click(*outside, settle=0.8)
    recorder = session.frame_recorder()
    recorder.start()
    for _ in range(3):
        session.click(*button, settle=0.03)
        session.click(*outside, settle=0.03)
    session.click(*button, settle=0.5)
    frames = recorder.stop()
    assert len(frames) >= 1
    mask = row_card_mask(scale)
    for index, frame in enumerate(frames):
        pixels = tone_row_pixels(frame.shot, card, scale).astype(np.int16)
        from_open = int(np.abs(pixels - opened)[mask].max())
        from_closed = int(np.abs(pixels - closed)[mask].max())
        if from_open >= 40 and from_closed >= 40:
            keep(session, "row-opened", opened)
            keep(session, "row-closed", closed)
            keep(session, f"row-frame-{index}", pixels)
        assert from_open < 40 or from_closed < 40, (
            f"frame {index} of {len(frames)} has the row half drawn: {from_open} from open, {from_closed} from closed"
        )
    final = tone_row_pixels(session.capture(), card, scale).astype(np.int16)
    assert np.abs(final - opened)[mask].max() < 40, "the last press opened the row"


def test_a_tone_chosen_with_the_pointer_is_the_one_typed(start, tools):
    """The row is opened with the button and a tone pressed: the picker types the emoji of the search in that tone."""
    session, state_dir = start()
    client = session.launch([str(tools["test_client"]), "textfield", "/tmp/typed-tone.txt"], title="test-client")
    session.wait_focused(client)
    time.sleep(0.8)
    typed = session.root / "tmp" / "typed-tone.txt"
    open_card(session)
    card = card_at(session)
    session.type("waving hand")
    time.sleep(0.5)
    session.click(card[0] + TONE_BUTTON[0], card[1] + TONE_BUTTON[1], settle=0.6)
    third = (card[0] + ROW_LEFT + 6 + 2 * 38 + 18, card[1] + ROW_TOP + 6 + 19)
    session.click(*third, settle=0.6)
    assert status(session)["tone"] == 2, "the third tone is chosen"
    assert status(session)["visible"], "the card stays when a tone is chosen"
    session.key("Return", settle=0.3)
    session.wait_until(lambda: typed.read_text() == "\U0001f44b\U0001f3fc", 15, "the waving hand in the third tone")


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
