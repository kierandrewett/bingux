"""A card's reveal as the compositor presented it: read out of recorded frames, and compared with the QML's curve.

`ShellPopup.qml` reveals a card with two `NumberAnimation`s on one clock, the card's opacity and its scale, along out cubic over
`Theme.popupOpenMotion` (160 ms); it closes with the opacity alone over `Theme.popupCloseMotion` (120 ms), the scale where it is
(`ShellPopup.qml:121-169`). A card shown again while it fades out keeps the opacity and scale it has, and runs on to the end from
there; a card closed while it opens fades out from the opacity it has reached. [`simulate`] plays those rules for a list of requests,
[`read`] reads the opacity and the width of the card from the frames of a recording; `session/test_surface_motion.py` finds the
delay between a request and the first frame of its motion that makes the two agree best.

The frames of a recording carry a bracket of when each was on the screen (`frames.Frame`), not a time: the compositor starts a card's
motion when the card's first picture reaches it, which is some tens of milliseconds after the request. That delay is the one number
fitted; everything else is the curve.
"""

from __future__ import annotations

from dataclasses import dataclass

import numpy as np


def out_cubic(t: float) -> float:
    t = min(1.0, max(0.0, t)) - 1.0
    return t * t * t + 1.0


@dataclass(frozen=True)
class Request:
    """A request at `at` (seconds, on the clock of the frames) to show (`to` 1) or hide (`to` 0) the card."""

    at: float
    to: float


OPEN_SECONDS = 0.16
CLOSE_SECONDS = 0.12
FROM_SCALE = 0.9


def simulate(
    requests: list[Request],
    delay: float,
    times: list[float],
    open_seconds: float = OPEN_SECONDS,
    close_seconds: float = CLOSE_SECONDS,
    from_scale: float = FROM_SCALE,
    up: bool = False,
) -> list[tuple[float, float]]:
    """The (opacity, scale) of the card at each of `times`, when each request starts its motion `delay` seconds after it was made.

    A request starts a fade from the opacity the card has to its target along out cubic: 0 or 1, over the open or the close time. An
    open also starts the scale on the way to 1, from the scale it has (0.9 for a card that was not up); a close leaves the scale
    alone. The card is up (whole, at scale 1) before the first request when `up` is true and gone otherwise.
    """
    initial = (1.0, 1.0) if up else (0.0, from_scale)
    segments: list[tuple[float, float, float, float, float, float]] = []
    # Each segment: start time, duration, opacity from and to, scale from and to; what it starts from is the value the segment
    # before it has reached by then.
    for request in sorted(requests, key=lambda r: r.at):
        start = request.at + delay
        opacity, scale = _value(segments, start, initial)
        seconds = open_seconds if request.to >= 0.5 else close_seconds
        scale_to = 1.0 if request.to >= 0.5 else scale
        segments.append((start, seconds, opacity, request.to, scale, scale_to))
    return [_value(segments, t, initial) for t in times]


def _value(segments, t: float, initial: tuple[float, float]) -> tuple[float, float]:
    """The (opacity, scale) at `t`: that of the last segment that has started, or `initial` before any has."""
    current = initial
    for start, seconds, o_from, o_to, s_from, s_to in segments:
        if t < start:
            break
        progress = out_cubic((t - start) / seconds) if seconds > 0 else 1.0
        current = (o_from + (o_to - o_from) * progress, s_from + (s_to - s_from) * progress)
    return current


@dataclass
class Reading:
    """One frame: when (the middle of its bracket), how opaque the card was in it, how wide, and the row its top edge is on."""

    begin: float
    end: float
    at: float
    opacity: float
    width: float | None
    top: int | None


def read(
    frames, blank: np.ndarray, final: np.ndarray, region: tuple[int, int, int, int], threshold: int = 8
) -> list[Reading]:
    """The opacity and width of the card in each recorded frame.

    `blank` is the screen without the card and `final` with it, both whole screens; `region` is where the card is (left, top, right,
    bottom) and is searched for the rest. The opacity is the share of the card's own change (final less blank) that the frame has
    over the blank, taken over the pixels the card changes by most. The width is the span of columns in `region` the frame changes
    from the blank by more than `threshold` levels, and is `None` for a frame the card does not show in.
    """
    left, top, right, bottom = region
    base = blank[top:bottom, left:right, :3].astype(np.int32)
    ideal = final[top:bottom, left:right, :3].astype(np.int32) - base
    weight = np.abs(ideal).sum(axis=2) > 30
    norm = float((ideal[weight] ** 2).sum()) or 1.0
    readings = []
    for frame in frames:
        pixels = frame.shot.pixels[top:bottom, left:right, :3].astype(np.int32)
        change = pixels - base
        opacity = float((change[weight] * ideal[weight]).sum()) / norm
        moved = np.abs(change).max(axis=2) > threshold
        columns = np.where(moved.any(axis=0))[0]
        rows = np.where(moved.any(axis=1))[0]
        shown = columns.size > 0
        readings.append(
            Reading(
                frame.begin,
                frame.end,
                (frame.begin + frame.end) / 2,
                opacity,
                float(columns[-1] - columns[0] + 1) if shown else None,
                int(rows[0]) + top if shown else None,
            )
        )
    return readings


def width_of(final: np.ndarray, blank: np.ndarray, region: tuple[int, int, int, int], threshold: int = 8) -> float:
    left, top, right, bottom = region
    moved = np.abs(
        final[top:bottom, left:right, :3].astype(np.int32) - blank[top:bottom, left:right, :3].astype(np.int32)
    )
    columns = np.where((moved.max(axis=2) > threshold).any(axis=0))[0]
    return float(columns[-1] - columns[0] + 1)


def in_motion(readings: list[Reading], low: float = 0.08, high: float = 0.92) -> list[Reading]:
    """The frames that show the card part way: neither gone nor whole."""
    return [r for r in readings if low < r.opacity < high]
