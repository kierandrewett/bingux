"""The motion of notification toasts in a real Gnoblin session, read from the frames the compositor presents.

Each test starts a headless Gnoblin with the `notifications` plugin and motion ON (the other notification tests run with
`BINGUX_REDUCED_MOTION=1`, which skips every slide), sends real notifications over the session bus, and records every frame the
compositor presents (`bxdesktop/frames.py`). What a frame shows of a toast is its left edge and how opaque it is; the QML's curves
(`NotificationStack.qml`: the entrance is 420 ms OutCubic from 396 px to the right and from opacity 0.65, the exit the same
way back, a reflow is 260 ms OutCubic) are fitted to those readings. The start of a motion is not known to the millisecond
(the compositor starts a motion when it applies the write), so each test fits the offset of the curve and judges the residual.
"""

from __future__ import annotations

import json
import os
import time

import numpy as np
import pytest
from bxdesktop import Session
from bxdesktop.kdl import SessionConfig, native_plugin
from test_notifications import (  # noqa: F401
    COLUMN,
    PLUGIN,
    binary,
    call,
    cards,
    close_point,
    history,
    notify,
    serving,
    state,
    wait_cards,
)

pytestmark = pytest.mark.needs_gnoblin

CARD, EDGE, SLIDE, TOP, GAP = 384, 12, 396, 40, 8
ENTRANCE, REFLOW = 0.420, 0.260
OPACITY_FROM = 0.65


def out_cubic(t: float) -> float:
    t = min(1.0, max(0.0, t)) - 1.0
    return t * t * t + 1.0


@pytest.fixture
def start(request, plugin_stack, artifact_root, binary):  # noqa: F811
    sessions: list[Session] = []

    def start(name: str = "", reduced_motion: bool = False, scale: int = 1, files: dict | None = None) -> Session:
        config = SessionConfig(
            renderer=request.config.getoption("--renderer"),
            plugins=(native_plugin(PLUGIN, binary),),
        )
        label = f"toastmotion-{request.node.name}{name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            env={"BINGUX_REDUCED_MOTION": "1"} if reduced_motion else {},
            home_files=files or {},
        )
        sessions.append(session)
        session.start()
        session.wait_until(lambda: state(session) == "running", 30, "the notifications plugin to run")
        output = session._objects("output")[0]["id"]
        session.gnoblinctl("output", "call", str(output), "apply", "mode=1920x1080@60.000", f"scale={scale}")
        session.relayout()
        time.sleep(1.0)
        session.wait_until(lambda: serving(session), 30, "Gnoblin to serve the notification name")
        left, top, right, bottom = session.size
        session.move((left + right) // 2, bottom - 20)
        return session

    yield start
    for session in sessions:
        session.stop()


class Reading:
    """What one presented frame shows of the toast column: its left edge and opacity, in logical pixels."""

    def __init__(
        self, begin: float, end: float, left: int | None, top: int | None, alpha: float | None, rows: int
    ) -> None:
        self.begin, self.end, self.left, self.top, self.alpha, self.rows = begin, end, left, top, alpha, rows

    def as_dict(self) -> dict:
        return {
            "begin": self.begin,
            "end": self.end,
            "left": self.left,
            "top": self.top,
            "alpha": self.alpha,
            "rows": self.rows,
        }


def logical(shot, width: int):
    pixels = shot.pixels
    step = max(1, round(pixels.shape[1] / width))
    return pixels[::step, ::step, :3].astype(np.int16)


def read_frames(frames, width: int, base, settled_fill: np.ndarray | None = None) -> list[Reading]:
    """Reads the first toast of every frame against the empty desktop `base` (a logical picture)."""
    out = []
    for frame in frames:
        picture = logical(frame.shot, width)
        box = (slice(TOP - 2, TOP + 260), slice(width - SLIDE - 40, width))
        diff = np.abs(picture[box] - base[box]).max(axis=2) > 24
        columns = np.nonzero(diff.sum(axis=0) > 14)[0]
        left = int(columns.min()) + width - SLIDE - 40 if len(columns) else None
        rows = np.nonzero(diff.sum(axis=1) > 30)[0]
        top = int(rows.min()) + TOP - 2 if len(rows) else None
        alpha = None
        if left is not None and top is not None and settled_fill is not None:
            sample = picture[top + 60, left + 6 : left + 12].mean(axis=0)
            alpha = float(np.clip((sample / np.maximum(settled_fill, 1)).mean(), 0.0, 1.5))
        out.append(Reading(frame.begin, frame.end, left, top, alpha, int(diff.any(axis=1).sum())))
    return out


def record(session: Session, action, seconds: float):
    recorder = session.frame_recorder()
    recorder.start()
    began = time.monotonic()
    action()
    time.sleep(seconds)
    return began, recorder.stop()


def mid_motion(readings, rest_left):
    """The readings with the toast more than 2 px away from both its resting place and its starting place."""
    return [r for r in readings if r.left is not None and rest_left + 2 < r.left < rest_left + SLIDE - 2]


def curve_residual(readings, rest_left, notified, motion=ENTRANCE, opening=True):
    """The worst distance, in pixels and in opacity, between the mid-motion readings and the QML curve, with the start of the
    motion (not known to the millisecond) set to what fits best between the request and a few seconds after it.

    A frame is a bracket of time, not a moment, so each reading may sit anywhere in its bracket."""
    best = None
    for step in range(0, 700):
        start = notified - 0.1 + step * 0.005
        worst_px = worst_alpha = 0.0
        for r in readings:
            options = []
            for fraction in (0.0, 0.25, 0.5, 0.75, 1.0):
                t = (r.begin + (r.end - r.begin) * fraction - start) / motion
                progress = out_cubic(t) if opening else 1.0 - out_cubic(t)
                left = rest_left + SLIDE * (1.0 - progress)
                alpha = OPACITY_FROM + (1.0 - OPACITY_FROM) * progress
                options.append((abs(left - r.left), abs(alpha - r.alpha) if r.alpha is not None else 0.0))
            px, alpha = min(options)
            worst_px, worst_alpha = max(worst_px, px), max(worst_alpha, alpha)
        if best is None or worst_px < best[0]:
            best = (worst_px, worst_alpha, start - notified)
    return best


def clear_toasts(session: Session, base) -> None:
    call(session, "notifications::clear")
    wait_cards(session, base, 0, timeout=30, name="toasts")


def test_a_toast_is_seen_and_slides_in_on_the_qml_curve(request, start):
    """With motion on, a real `Notify` shows a toast, and the frames show it slide in from the right along 420 ms OutCubic from
    396 px and from 0.65 opacity. Frames are the compositor's own, so on a loaded machine a few are missed: the test tries again
    (up to four times) until a recording holds a frame in the middle of the motion, and every frame of every recording must be on
    the curve."""
    skip_on_flat_look(request)
    session = start(scale=int(os.environ.get("NF5_SCALE", "1")))
    left, top, right, bottom = session.size
    width = right - left
    base = logical(session.settled(), width)
    column = (width - 440, 0, width, bottom - top)
    base_shot = session.settled(column)
    seen_moving = 0
    attempts = []
    for attempt in range(4):
        began, frames = record(
            session, lambda: notify(session, "Download finished", "report.pdf was saved", app="Files"), 3.0
        )
        # `began` precedes the request, which is what the curve's start is searched from.
        settled = logical(session.settled(), width)
        session.screenshot(f"toast-settled-{attempt}")
        final = np.nonzero(np.abs(settled - base)[TOP : TOP + 200, width - SLIDE - 40 :].max(axis=2).sum(axis=0) > 60)[
            0
        ]
        assert len(final), "no toast is on screen three seconds after the notification"
        rest_left = int(final.min()) + width - SLIDE - 40
        fill = settled[TOP + 60, rest_left + 6 : rest_left + 12].mean(axis=0)
        readings = read_frames(frames, width, base, fill)
        (session.artefacts / f"toast-frames-{attempt}.json").write_text(
            json.dumps(
                {"began": began, "width": width, "rest_left": rest_left, "frames": [r.as_dict() for r in readings]},
                indent=1,
            )
        )
        seen = [r for r in readings if r.left is not None]
        assert seen, f"no recorded frame shows a toast ({len(frames)} frames)"
        assert abs(rest_left - (width - SLIDE)) <= 2, (
            f"the toast rests at {rest_left}, not {width - SLIDE} (12 px from the edge)"
        )
        moving = mid_motion(seen, rest_left)
        lefts = [r.left for r in seen]
        assert lefts == sorted(lefts, reverse=True), f"the toast moves back and forth: {lefts}"
        print(
            f"attempt {attempt}: frames {len(frames)}, with a toast {len(seen)}, mid-motion {len(moving)}; rest edge {rest_left}"
        )
        for r in seen[:40]:
            print(f"  t={r.end - began:6.3f} left={r.left} top={r.top} alpha={r.alpha}")
        if moving:
            px, alpha, offset = curve_residual(moving, rest_left, began)
            print(f"  curve: worst {px:.1f} px, {alpha:.2f} opacity, motion starts {offset:+.2f} s after the request")
            assert px <= 16, f"the toast is {px:.1f} px off the QML's OutCubic curve"
            assert alpha <= 0.15, f"the toast's opacity is {alpha:.2f} off the QML's curve"
            assert all(r.alpha is None or 0.5 <= r.alpha <= 1.1 for r in moving), [r.alpha for r in moving]
            seen_moving += len(moving)
            if seen_moving >= 2:
                break
        attempts.append(len(frames))
        clear_toasts(session, base_shot)
    if not seen_moving:
        draw = max(float(o.get("properties", {}).get("frame_draw_max_ms", 0.0)) for o in session._objects("output"))
        if draw > ENTRANCE * 1000 / 3:
            pytest.skip(
                f"the renderer needs up to {draw:.0f} ms for a frame, so a {ENTRANCE * 1000:.0f} ms motion has no frame of its own"
            )
    assert seen_moving, (
        f"no recorded frame of four attempts shows the toast between its start and its place: {attempts} frames each"
    )
    session.log_report().assert_clean()


class Held:
    """The raw virtual pointer, for pointer events that must follow each other within milliseconds."""

    def __init__(self, session: Session) -> None:
        self.session = session

    def move(self, x: int, y: int) -> None:
        left, top, _, _ = self.session.size
        self.session._pointer.send(f"move {x - left} {y - top}")

    def press(self) -> float:
        self.session._pointer.send("press left")
        return time.monotonic()

    def release(self) -> float:
        self.session._pointer.send("release left")
        return time.monotonic()


def after(readings, moment: float):
    """The readings of frames that were on the screen after `moment`."""
    return [r for r in readings if r.begin >= moment]


def test_toasts_follow_an_output_resize(start):
    """A toast on screen moves to the new right edge when the output's size changes, and one that comes after it is made there."""
    session = start()
    output = session._objects("output")[0]["id"]
    notify(session, "Before the resize", "made at 1920 px", app="Files")
    first = session.settled(COLUMN)
    zero = np.zeros_like(first.pixels)

    class Black:
        pixels = zero

    session.wait_until(lambda: len(cards(session.capture(), Black)) == 1, 30, "the toast")
    session.gnoblinctl("output", "call", str(output), "apply", "mode=1600x900@60.000", "scale=1")
    session.relayout()
    left, top, right, bottom = session.size
    assert (right - left, bottom - top) == (1600, 900), session.size
    box = (1600 - 440, 0, 1600, 900)
    black = type("Black", (), {"pixels": np.zeros((900, 1600, 3), dtype=np.uint8)})

    def at_the_new_edge():
        found = cards(session.capture(), black, box=box)
        return found if len(found) == 1 and abs(found[0][0] - (1600 - SLIDE)) <= 3 else None

    found = session.wait_until(at_the_new_edge, 30, "the toast at the new right edge")
    assert abs(found[0][1] - TOP) <= 3, found
    session.screenshot("resized-1600")
    notify(session, "After the resize", "made at 1600 px", app="Files")

    def two_at_the_new_edge():
        found = cards(session.capture(), black, box=box)
        return found if len(found) == 2 and all(abs(f[0] - (1600 - SLIDE)) <= 3 for f in found) else None

    session.wait_until(two_at_the_new_edge, 30, "both toasts at the new right edge")
    session.gnoblinctl("output", "call", str(output), "apply", "mode=1920x1080@60.000", "scale=1")
    session.relayout()
    wide = type("Black", (), {"pixels": np.zeros((1080, 1920, 3), dtype=np.uint8)})

    def back_at_1920():
        found = cards(session.capture(), wide, box=COLUMN)
        return found if len(found) == 2 and all(abs(f[0] - (1920 - SLIDE)) <= 3 for f in found) else None

    session.wait_until(back_at_1920, 30, "both toasts at the right edge of the larger output")
    session.log_report().assert_clean()


def test_a_swipe_goes_on_from_where_the_card_is_held(start):
    """A swipe moves the card with the pointer. Let go short of 48 px, the card slides back from where it was held; let go past 48 px,
    it slides out from there. Neither starts again from the card's place."""
    session = start()
    width = session.size[2] - session.size[0]
    base = logical(session.settled(), width)
    rest = width - SLIDE
    held = Held(session)
    for distance, leaves in ((30, False), (70, True)):
        notify(session, "Swipe me", f"let go at {distance} px", app="Files")
        session.settled(COLUMN)
        fill_shot = logical(session.settled(COLUMN), width)
        fill = fill_shot[TOP + 60, rest + 6 : rest + 12].mean(axis=0)
        y = TOP + 60
        session.move(rest + 100, y)
        session.press()
        for step in range(1, 7):
            session.move(rest + 100 + distance * step // 6, y, settle=0.15)
        time.sleep(0.8)
        shot = logical(session.settled(COLUMN), width)
        held_left = (
            int(np.nonzero(np.abs(shot - base)[TOP : TOP + 200, rest - 20 :].max(axis=2).sum(axis=0) > 60)[0].min())
            + rest
            - 20
        )
        session.screenshot(f"card-held-at-{distance}-px")
        assert abs(held_left - (rest + distance)) <= 3, (
            f"the card is {held_left - rest} px along while held at {distance}"
        )
        recorder = session.frame_recorder()
        recorder.start()
        let_go = held.release()
        time.sleep(2.0)
        readings = after(read_frames(recorder.stop(), width, base, fill), let_go - 0.05)
        seen = [r for r in readings if r.left is not None]
        lefts = [r.left for r in seen]
        print(f"distance {distance}: after the release {lefts}")
        if leaves:
            assert not seen or seen[0].left >= rest + distance - 3, (
                f"the card started again from {seen[0].left - rest} px, not from {distance}"
            )
            assert lefts == sorted(lefts), f"a card leaving moves back: {lefts}"
            session.wait_until(
                lambda: (
                    not cards(session.capture(), type("B", (), {"pixels": np.zeros((1080, 1920, 3), dtype=np.uint8)}))
                ),
                30,
                "the card to leave",
            )
            call(session, "notifications::clear")
        else:
            if seen:
                assert seen[0].left <= rest + distance + 3, (
                    f"the card jumped to {seen[0].left - rest} px from {distance}"
                )
                assert lefts == sorted(lefts, reverse=True), f"a card coming back moves out again: {lefts}"
            ended = left_edge(session, width, base)
            assert ended is not None and abs(ended - rest) <= 2, f"the card ends at {ended}, not at its place {rest}"
            call(session, "notifications::clear")
        session.settled(COLUMN)
    session.log_report().assert_clean()


def left_edge(session: Session, width: int, base) -> int | None:
    """The left edge of the toast in a screenshot taken now, or None when none shows."""
    picture = logical(session.capture(), width)
    columns = np.nonzero(np.abs(picture - base)[TOP : TOP + 200, width - SLIDE - 40 :].max(axis=2).sum(axis=0) > 60)[0]
    return int(columns.min()) + width - SLIDE - 40 if len(columns) else None


def attempt_interrupt(session: Session, width: int, base, mode: str, delay: float):
    """One try of a press on a card that is sliding. `mode` is "in" (the card is arriving) or "out" (it is leaving because its
    close button was pressed). The pointer is pressed `delay` seconds after the request or the click, held for a while, and let go. Returns what a frame showed last before the press, what two stills taken while the button was down show, and where the
    card ended (each a left edge, or None when no card shows)."""
    rest = width - SLIDE
    held = Held(session)
    recorder = session.frame_recorder()
    session.move(width // 2, session.size[3] - 20)
    recorder.start()
    if mode == "in":
        notify(session, "Interrupt me", "press while I arrive", app="test")
        held.move(rest + 360, TOP + 70)
        time.sleep(delay)
        held.move(rest + 361, TOP + 70)
        point = (rest + 361, TOP + 70)
        pressed = held.press()
    else:
        notify(session, "Interrupt me", "press while I leave", app="test")
        session.settled(COLUMN)
        x, y = close_point((rest, TOP, rest + CARD, TOP + 115))
        session.move(x - 40, y + 20)
        time.sleep(0.6)
        session.move(x, y)
        time.sleep(0.4)
        held.press()
        held.release()
        time.sleep(delay)
        point = (x, y)
        pressed = held.press()
    time.sleep(0.3)
    first = left_edge(session, width, base)
    time.sleep(0.8)
    second = left_edge(session, width, base)
    # A swipe back, not a click and not on past the dismiss distance: a card held far out and pulled further is dismissed, as
    # `NotificationStack.qml` does, and one pulled back goes back to its place.
    held.move(point[0] - 14, point[1])
    time.sleep(0.2)
    let_go = held.release()
    time.sleep(2.5)
    ended = left_edge(session, width, base)
    readings = read_frames(recorder.stop(), width, base, None)
    before = [r.left for r in readings if r.left is not None and r.end <= pressed]
    print(f"  after the release: {[r.left for r in after(readings, let_go - 0.05)]}")
    return rest, (before[-1] if before else None), (first, second), ended, readings, let_go


def hit(rest: int, stills) -> bool:
    """Whether both stills show the card between its place and its start, and in the same place."""
    first, second = stills
    return first is not None and second is not None and abs(first - second) <= 2 and rest + 6 < first < rest + SLIDE - 6


def skip_on_flat_look(request) -> None:
    """The flat look (`--renderer software`) has no motion (`Theme.reducedMotion`): a card is at its place in its first frame."""
    if request.config.getoption("--renderer") == "software":
        pytest.skip("the flat look has no motion; the glass look is tested on --renderer gles")


def release_pointer(session: Session, width: int) -> None:
    session.move(width // 2, session.size[3] - 20)


def test_a_press_on_a_card_that_is_sliding_in_stops_it_where_it_is_drawn(request, start):
    """The press lands while the toast arrives (the motion is 420 ms, so the test presses 0 to 270 ms after the request, one try each, until one does): the card
    stays where it was drawn for as long as the button is down, and slides back to its place when it is let go."""
    skip_on_flat_look(request)
    session = start()
    width = session.size[2] - session.size[0]
    base = logical(session.settled(), width)
    base_shot = session.settled((width - 440, 0, width, session.size[3] - session.size[1]))
    outcomes = []
    for attempt in range(10):
        rest, before, stills, ended, readings, let_go = attempt_interrupt(session, width, base, "in", 0.03 * attempt)
        print(f"attempt {attempt}: last frame before the press {before}, held {stills}, ended {ended}")
        if hit(rest, stills):
            assert before is None or stills[0] <= before + 3, (
                f"the card was drawn at {before} and held at {stills[0]}: it jumped back"
            )
            assert ended is not None and abs(ended - rest) <= 2, f"the card ends at {ended}, not at its place {rest}"
            return
        outcomes.append(stills)
        release_pointer(session, width)
        call(session, "notifications::clear")
        wait_cards(session, base_shot, 0, timeout=30, name="toasts")
    pytest.fail(f"ten presses missed the 420 ms of the arrival (what the stills showed: {outcomes})")


def test_a_press_on_a_card_that_is_sliding_out_takes_the_dismissal_back(request, start):
    """The close button is pressed, and a second press lands on the card while it leaves (0 to 270 ms after the click, one try each): the card stops where it
    is drawn and, let go, slides back to its place and stays."""
    skip_on_flat_look(request)
    session = start()
    width = session.size[2] - session.size[0]
    base = logical(session.settled(), width)
    base_shot = session.settled((width - 440, 0, width, session.size[3] - session.size[1]))
    outcomes = []
    for attempt in range(10):
        rest, before, stills, ended, readings, let_go = attempt_interrupt(session, width, base, "out", 0.03 * attempt)
        print(f"attempt {attempt}: last frame before the press {before}, held {stills}, ended {ended}")
        if hit(rest, stills):
            assert before is None or stills[0] >= before - 3, (
                f"the card was drawn at {before} and held at {stills[0]}: it jumped back"
            )
            assert ended is not None and abs(ended - rest) <= 2, (
                f"the card ends at {ended}: the dismissal was not taken back"
            )
            return
        outcomes.append(stills)
        release_pointer(session, width)
        call(session, "notifications::clear")
        wait_cards(session, base_shot, 0, timeout=30, name="toasts")
    pytest.fail(f"ten presses missed the 420 ms of the exit (what the stills showed: {outcomes})")
