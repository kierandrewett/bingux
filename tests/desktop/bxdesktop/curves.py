"""Holding a motion that was read from recorded frames to its curve.

`frames.py` gives every frame the compositor presented, each with a bracket of when it was on the screen. A test of a motion reads one
number from each frame (a card's width, a marker's colour), and these helpers hold the numbers to the curve over each frame's bracket.

The motion starts some time after the input that asked for it: the click goes to the compositor, then to the plugin, and the first frame
of the motion is drawn at its next turn, which on a busy machine is a hundred milliseconds or more. So the curve is held to the frames
for the one delay at which all of them fit (`best_delay`): the shape and the length of the motion are tested, not how soon a loaded
machine begins.
"""

from __future__ import annotations

from collections.abc import Callable, Sequence
from dataclasses import dataclass

from .frames import Frame

# What a frame's bracket may be out by: the time between the compositor drawing a frame and the recorder's request for the one before.
SLACK = 0.02
# The longest delay between the input and the first frame of the motion that is looked for, in seconds.
LATENCY = 0.6


def out_cubic(t: float) -> float:
    """`Easing.OutCubic`."""
    t = min(1.0, max(0.0, t)) - 1.0
    return t * t * t + 1.0


def linear(t: float) -> float:
    return min(1.0, max(0.0, t))


@dataclass(frozen=True)
class Sample:
    """The number read from one frame, and the frame."""

    frame: Frame
    value: float


def samples(frames: Sequence[Frame], read: Callable[[Frame], float | None], asked: float) -> list[Sample]:
    """The frames that were presented after `asked` (`time.monotonic()`) and show the thing, with what each shows."""
    found = []
    for frame in frames:
        if frame.end < asked - SLACK:
            continue
        value = read(frame)
        if value is not None:
            found.append(Sample(frame, value))
    return found


def violations(
    points: Sequence[Sample],
    asked: float,
    delay: float,
    curve: Callable[[float], float],
    seconds: float,
    *,
    rising: bool,
    tolerance: float,
) -> list[str]:
    """What is off the curve if the motion started `delay` seconds after `asked`: the progress (0 to 1) of each frame against the
    curve's progress over the frame's bracket."""
    found = []
    for point in points:
        frame = point.frame
        low = curve((frame.begin - asked - delay - SLACK) / seconds)
        high = curve((frame.end - asked - delay + SLACK) / seconds)
        low, high = (low, high) if rising else (1.0 - high, 1.0 - low)
        if not low - tolerance <= point.value <= high + tolerance:
            found.append(
                f"at {frame.end - asked:+.3f} s the progress is {point.value:.2f}, the curve has {low:.2f}..{high:.2f} there"
            )
    return found


def best_delay(
    points: Sequence[Sample],
    asked: float,
    curve: Callable[[float], float],
    seconds: float,
    *,
    rising: bool,
    tolerance: float,
) -> tuple[float, list[str]]:
    """The delay (0 to `LATENCY`) at which fewest frames are off the curve, and what is off at it."""
    delays = [step / 100 for step in range(0, round(LATENCY * 100) + 1, 2)]
    best = min(
        delays,
        key=lambda delay: (
            len(violations(points, asked, delay, curve, seconds, rising=rising, tolerance=tolerance)),
            delay,
        ),
    )
    return best, violations(points, asked, best, curve, seconds, rising=rising, tolerance=tolerance)


def describe(points: Sequence[Sample], asked: float) -> str:
    return ", ".join(f"[{p.frame.begin - asked:+.3f}..{p.frame.end - asked:+.3f}: {p.value:.2f}]" for p in points)


def assert_on_the_curve(
    points: Sequence[Sample],
    asked: float,
    curve: Callable[[float], float],
    seconds: float,
    label: str,
    *,
    rising: bool,
    tolerance: float = 0.1,
) -> list[float]:
    """Holds every frame to the curve and returns the progress of the frames that are part of the way (between 3 and 97 %)."""
    delay, found = best_delay(points, asked, curve, seconds, rising=rising, tolerance=tolerance)
    assert not found, (
        f"{label}: with the motion starting {delay:.2f} s late, {len(found)} frame(s) are off the curve: {'; '.join(found)}; "
        f"every frame: {describe(points, asked)}"
    )
    return [p.value for p in points if 0.03 < p.value < 0.97]


def one_way(points: Sequence[Sample], asked: float, label: str, *, rising: bool, tolerance: float = 0.05) -> None:
    """The progress goes one way, from the first frame to the last, and never turns back."""
    assert points, f"{label}: no frame shows it"
    turns = [
        f"{b.frame.end - asked:+.3f} ({a.value:.2f} to {b.value:.2f})"
        for a, b in zip(points, points[1:], strict=False)
        if (b.value < a.value - tolerance if rising else b.value > a.value + tolerance)
    ]
    assert not turns, f"{label}: it turned back at {turns}: {describe(points, asked)}"
