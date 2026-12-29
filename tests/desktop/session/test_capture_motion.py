"""The capture tool's motion, read from every frame the compositor presents (design/surfaces/capture.md, "Motion").

Each test starts the `bingux-capture` plugin in a headless Gnoblin, makes a motion happen with the keyboard or the pointer, and reads
`session.frame_recorder()` (`bxdesktop/frames.py`): every frame the compositor presented, with a bracket of when it was on the screen.
A screenshot taken with `grim` takes half a second on a loaded machine and misses a motion of 100 to 180 ms altogether.

What the QML does, and what is held here (`CaptureTool.qml`; the line numbers are of the file as it was before it was removed):

| What                          | Property            | Duration | Curve    | Starts when                              | QML          |
| ----------------------------- | ------------------- | -------- | -------- | ---------------------------------------- | ------------ |
| Page swap, card growth        | width, height, place | 180 ms  | OutCubic | the settings toggle, Escape, the back button | `:1085-1107` |
| Toolbar dim                   | card opacity        | 100 ms   | OutCubic | a press is held on the region            | `:1065-1075` |
| Corner marker                 | colour              | 100 ms   | OutCubic | the pointer comes on a handle            | `CaptureRegionMarker.qml:14-18` |

A frame shows the card as the rows and columns that differ from the empty desktop behind it (a screen capture has no shade, so what is
behind the card is the desktop's own black), and the test holds each frame's width, height and bottom edge to the curve over the frame's
bracket (`bxdesktop/curves.py`). The motion starts some time after the click, so the curve is held for the one delay at which all frames
fit: its shape and its length are tested, not how soon a loaded machine begins.

The motions are read on `--renderer gles`, the glass look. The software renderer is the flat look, which has no `program` effects, and
the toolbar's motions take 0 ms on it (`design/surfaces/capture.md`, "Motion"): there is no part of the way to see, so the tests of a
curve skip on it (`glass`), and the swap in one frame is held there instead (`flat`).

The Advanced row's chevron (`ControlRow.qml:186-191`, 120 ms) is read in `crates/ui/src/desktop/capture_motion_tests.rs`, where the
animation clock is stepped by hand: the settings page shows a chevron only on a recording's page, and a recording starts a worker.
"""

from __future__ import annotations

import time
from dataclasses import dataclass

import numpy as np
import pytest
from bxdesktop import Session
from bxdesktop.curves import Sample, assert_on_the_curve, one_way, out_cubic, samples
from bxdesktop.frames import Frame, Frames
from test_capture import capture_binary, configure, start, status, tools  # noqa: F401  (fixtures and helpers of the capture tests)

pytestmark = pytest.mark.needs_gnoblin


@pytest.fixture
def glass(request) -> None:
    """Skips a test on the software renderer, the flat look, whose motions take no time."""
    if request.config.getoption("--renderer") == "software":
        pytest.skip("the flat look (the software renderer) has no motions; the glass look is tested on --renderer gles")


@pytest.fixture
def flat(request) -> None:
    """Skips a test on a renderer that draws the glass look."""
    if request.config.getoption("--renderer") != "software":
        pytest.skip("the glass look animates; the flat look is tested on --renderer software")


OUTPUT = (1920, 1080)
COMPACT = (320, 176)
EXPANDED_WIDTH = 360
BOTTOM = 1080 - 24
SETTINGS_TOGGLE = (1086, 1016)
# The part of the output the card moves in, and how many pixels of a row or a column must differ for it to be the card's. Beside the card
# there are the close button on its corner (32 pixels across, with its shadow) and, while the pointer is on the settings toggle, the
# tooltip's bubble over its right edge (about 40 pixels high, 32 of them outside): on any row or column outside the card they add up to
# under 80, and the card is at least 176 high and 320 wide.
SEARCH = (700, 400, 1240, 1068)
EDGE = 100
# What a pixel may differ from the empty desktop and still be the empty desktop.
DIFFERENT = 12
# What a progress read from pixels may be out by: the card's outline and the rounding of its size.
TOLERANCE = 0.1
# How many frames must show the card part of the way before a motion counts as seen: on a busy machine the compositor's loop takes 50 to
# 150 ms a turn, and a motion of 180 ms falls in one frame or none of them.
PART_WAY = 1
ATTEMPTS = 12
SWAP_MS = 0.18
DIM_MS = 0.1


@dataclass(frozen=True)
class Card:
    left: int
    top: int
    right: int
    bottom: int

    @property
    def width(self) -> int:
        return self.right - self.left

    @property
    def height(self) -> int:
        return self.bottom - self.top


def card_in(frame: Frame) -> Card | None:
    """The card: the rows and the columns of the lower middle of the output where enough pixels differ from the black desktop."""
    left, top, right, bottom = SEARCH
    pixels = frame.shot.pixels[top:bottom, left:right, :3].astype(np.int16)
    mask = pixels.max(axis=2) > DIFFERENT
    rows = np.flatnonzero(mask.sum(axis=1) >= EDGE)
    columns = np.flatnonzero(mask.sum(axis=0) >= EDGE)
    if not len(rows) or not len(columns):
        return None
    return Card(left + int(columns[0]), top + int(rows[0]), left + int(columns[-1]) + 1, top + int(rows[-1]) + 1)


def open_tool(session: Session) -> None:
    """The selector and the toolbar over a screen capture: no shade, so the desktop behind the card is black."""
    session.key("Alt_L", "s", settle=0.3)
    session.wait_until(lambda: status(session)["opened"], 60, "the selector to open")
    session.wait_until(lambda: status(session)["toolbar"] is not None, 20, "the toolbar")
    configure(session, target="screen")
    time.sleep(1.0)


def started(start, **options) -> Session:  # noqa: F811
    session, _ = start(client="/nonexistent/bingux-shell-client", **options)
    open_tool(session)
    return session


def at_rest(session: Session, width: int) -> dict:
    """The toolbar once it is `width` wide and its pages have stopped."""
    session.wait_until(lambda: status(session)["toolbar"]["width"] == width, 20, "the card to reach its size")
    time.sleep(0.6)
    return status(session)["toolbar"]


def sampled(session: Session, act, after: float = 1.0) -> tuple[Frames, float]:
    """Every frame from before `act` until `after` seconds past it, and the time (`time.monotonic()`) `act` asked for the change."""
    recorder = session.frame_recorder()
    recorder.start()
    try:
        time.sleep(0.25)
        asked = act()
        time.sleep(after)
    finally:
        frames = recorder.stop()
    return frames, asked


def toggle_settings(session: Session) -> float:
    session.move(*SETTINGS_TOGGLE)
    asked = time.monotonic()
    session.click(settle=0.1)
    return asked


def escape(session: Session) -> float:
    asked = time.monotonic()
    session.key("Escape", settle=0.1)
    return asked


def width_progress(frame: Frame) -> float | None:
    card = card_in(frame)
    return None if card is None else (card.width - COMPACT[0]) / (EXPANDED_WIDTH - COMPACT[0])


def seen_in_time(label: str, attempt, reset) -> None:
    """Makes the motion (`attempt` holds it to everything and returns how many frames showed it part of the way) until `PART_WAY`
    frames did, undoing it with `reset` between attempts."""
    counts: list[int] = []
    for _ in range(ATTEMPTS):
        counts.append(attempt())
        if counts[-1] >= PART_WAY:
            return
        reset()
    pytest.fail(
        f"{label}: in {ATTEMPTS} attempts the most frames part of the way was {max(counts)} ({counts}); {PART_WAY} are needed"
    )


def swap_attempt(session: Session, *, opening: bool, height: float, label: str) -> int:
    frames, asked = sampled(session, (lambda: toggle_settings(session)) if opening else (lambda: escape(session)))
    cards = [(frame, card_in(frame)) for frame in frames if frame.end >= asked - 0.02]
    shown = [(frame, card) for frame, card in cards if card is not None]
    assert shown, f"{label}: no frame shows the card"
    for frame, card in shown:
        assert abs(card.bottom - BOTTOM) <= 1, (
            f"{label}: the card's bottom edge is at {card.bottom} in the frame ending {frame.end - asked:+.3f}, not {BOTTOM}: {card}"
        )
        assert abs(card.left + card.right - OUTPUT[0]) <= 2, (
            f"{label}: the card left the middle of the output in the frame ending {frame.end - asked:+.3f}: {card}"
        )
    rising = opening
    width = samples(frames, width_progress, asked)
    grown = samples(
        frames,
        lambda frame: None if (card := card_in(frame)) is None else (card.height - COMPACT[1]) / (height - COMPACT[1]),
        asked,
    )
    one_way(width, asked, f"{label} (width)", rising=rising)
    one_way(grown, asked, f"{label} (height)", rising=rising)
    part = assert_on_the_curve(width, asked, out_cubic, SWAP_MS, f"{label} (width)", rising=rising, tolerance=TOLERANCE)
    assert_on_the_curve(grown, asked, out_cubic, SWAP_MS, f"{label} (height)", rising=rising, tolerance=TOLERANCE)
    last = shown[-1][1]
    end = (EXPANDED_WIDTH, round(height)) if opening else COMPACT
    assert (last.width, last.height) == pytest.approx(end, abs=2), (
        f"{label}: the motion ends at {end}, the last frame has {last}"
    )
    return len(part)


def keep(session: Session, name: str, frames: Frames, asked: float) -> None:
    from PIL import Image

    folder = session.artefacts / "motion"
    folder.mkdir(parents=True, exist_ok=True)
    for frame in frames:
        Image.fromarray(frame.shot.pixels[..., :3]).save(
            folder / f"{name}-{frame.end - asked:+.3f}.png", compress_level=1
        )


def test_the_settings_page_grows_the_card_over_180_ms_on_out_cubic_with_its_bottom_edge_held(start, glass):  # noqa: F811
    session = started(start)
    height = float(at_rest(session, COMPACT[0])["height"])
    assert height == COMPACT[1]
    session.move(*SETTINGS_TOGGLE)
    session.click(settle=0.3)
    height = float(at_rest(session, EXPANDED_WIDTH)["height"])
    escape(session)
    at_rest(session, COMPACT[0])

    def attempt() -> int:
        return swap_attempt(session, opening=True, height=height, label="opening the settings page")

    def reset() -> None:
        escape(session)
        at_rest(session, COMPACT[0])

    seen_in_time("opening the settings page", attempt, reset)


def test_escape_and_the_back_button_shrink_the_card_the_same_way(start, glass):  # noqa: F811
    session = started(start)
    session.move(*SETTINGS_TOGGLE)
    session.click(settle=0.3)
    height = float(at_rest(session, EXPANDED_WIDTH)["height"])

    def attempt() -> int:
        return swap_attempt(session, opening=False, height=height, label="Escape from the settings page")

    def reset() -> None:
        toggle_settings(session)
        at_rest(session, EXPANDED_WIDTH)

    seen_in_time("Escape from the settings page", attempt, reset)


def test_with_reduced_motion_the_pages_swap_in_one_frame(start):  # noqa: F811
    session = started(start, reduced=True)
    frames, asked = sampled(session, lambda: toggle_settings(session))
    widths = [card.width for frame in frames if frame.end >= asked - 0.02 and (card := card_in(frame)) is not None]
    assert widths and widths[-1] == EXPANDED_WIDTH, widths
    assert all(width in (COMPACT[0], EXPANDED_WIDTH) for width in widths), f"the card was part of the way: {widths}"


def test_on_the_software_renderer_the_pages_swap_in_one_frame(start, flat):  # noqa: F811
    session = started(start)
    for opening in (True, False):
        frames, asked = sampled(session, (lambda: toggle_settings(session)) if opening else (lambda: escape(session)))
        widths = [card.width for frame in frames if frame.end >= asked - 0.02 and (card := card_in(frame)) is not None]
        assert widths and widths[-1] == (EXPANDED_WIDTH if opening else COMPACT[0]), widths
        assert all(width in (COMPACT[0], EXPANDED_WIDTH) for width in widths), f"the card was part of the way: {widths}"
        at_rest(session, EXPANDED_WIDTH if opening else COMPACT[0])


def test_the_toolbar_dims_to_a_quarter_over_100_ms_while_a_press_is_held_on_the_region(start, glass):  # noqa: F811
    session = started(start)
    configure(session, target="region")
    time.sleep(0.6)
    before = session.settled().pixels
    card = Card(800, 880, 1120, 1056)
    probe = (card.left + 40, card.top + 6)
    outside = (card.left - 12, probe[1])
    rest = float(before[probe[1], probe[0], :3].astype(int).sum())
    backdrop = float(before[outside[1], outside[0], :3].astype(int).sum())
    assert rest > backdrop + 30, (rest, backdrop)

    def opacity(frame: Frame) -> float | None:
        pixels = frame.shot.pixels
        value = float(pixels[probe[1], probe[0], :3].astype(int).sum())
        floor = float(pixels[outside[1], outside[0], :3].astype(int).sum())
        return (value - floor) / (rest - backdrop)

    def attempt(down: bool) -> int:
        session.move(100, 100)

        def act() -> float:
            asked = time.monotonic()
            if down:
                session.press(settle=0.1)
            else:
                session.release(settle=0.1)
            return asked

        frames, asked = sampled(session, act, after=0.8)
        points = samples(frames, opacity, asked)
        # 1 to 0.25: the progress of the dim is how far the opacity has gone down.
        progress = [Sample(point.frame, (1.0 - point.value) / 0.75) for point in points]
        part = assert_on_the_curve(
            progress, asked, out_cubic, DIM_MS, "the dim" if down else "the dim lifting", rising=down, tolerance=0.15
        )
        return len(part)

    seen_in_time("the toolbar dims", lambda: attempt(True), lambda: session.release(settle=0.5))
    session.release(settle=0.5)
    seen_in_time("the toolbar comes back", lambda: (session.press(settle=0.5), attempt(False))[1], lambda: None)


def test_a_corner_marker_turns_to_the_accent_over_100_ms_when_the_pointer_comes_on_it(start, glass):  # noqa: F811
    session = started(start)
    configure(session, target="region")
    time.sleep(0.6)
    corner = (384, 216)
    session.move(900, 400)
    time.sleep(0.5)
    rest = session.settled().pixels[corner[1], corner[0], :3].astype(int)
    session.move(*corner)
    time.sleep(0.8)
    held = session.settled().pixels[corner[1], corner[0], :3].astype(int)
    assert abs(int(rest[0]) - int(held[0])) > 60, (rest, held)
    session.move(900, 400)
    time.sleep(0.8)

    def progress(frame: Frame) -> float | None:
        red = int(frame.shot.pixels[corner[1], corner[0], 0])
        return (rest[0] - red) / (rest[0] - held[0])

    def attempt(onto: bool) -> int:
        def act() -> float:
            asked = time.monotonic()
            session.move(*(corner if onto else (900, 400)), settle=0.1)
            return asked

        frames, asked = sampled(session, act, after=0.8)
        points = samples(frames, progress, asked)
        part = assert_on_the_curve(points, asked, out_cubic, DIM_MS, "the marker's colour", rising=onto, tolerance=0.2)
        return len(part)

    seen_in_time("the marker turns to the accent", lambda: attempt(True), lambda: session.move(900, 400, settle=0.5))
    seen_in_time("the marker turns back", lambda: attempt(False), lambda: session.move(*corner, settle=0.5))
