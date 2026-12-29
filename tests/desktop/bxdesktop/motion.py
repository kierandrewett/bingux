"""Reading a window's pose out of recorded frames, and holding the poses to the curves of a motion.

A frame (`frames.py`) is a picture of the output and a bracket of when it was on the screen. A window is found in it as what differs
from the picture of the empty desktop: how much of itself it shows (its opacity, when a window is a solid colour in the middle) and
the box it fills (its scale). A pose read from a frame is held to the curve over the whole bracket of the frame, with a slack for the
time between the compositor drawing a frame and the recorder asking for the one before, and the curve starts at the time the plugin
that plays it says it wrote it, plus one delay that fits all the frames of a test (the compositor plays a timed write from its next
turn, which on a loaded machine is later by a few frames).
"""

from __future__ import annotations

import json
import subprocess
from collections.abc import Callable
from dataclasses import dataclass
from pathlib import Path

import numpy as np

REPO = Path(__file__).resolve().parents[3]

# How far a pixel may differ from the empty desktop and still be the same, and how few changed pixels are noise (a cursor, a dot).
DIFFERENT = 40
NOISE = 400
# What a frame's bracket may be out by.
SLACK = 0.02
# What a pose read from pixels may be out by, as a share of its travel: the rounding of a scaled picture and of an edge.
TOLERANCE = 0.12
# The latest a motion may start after the plugin wrote it, in seconds.
LATENCY = 0.4
# A frame that shows less than this share of the settled window's strength has nothing of the window in it yet.
FAINT = 0.12


def gap(shot, empty, region: tuple[int, int, int, int]):
    """How far each pixel of `region` is from the empty desktop: the largest difference of its channels."""
    left, top, right, bottom = region
    difference = np.abs(
        shot.pixels[top:bottom, left:right].astype(np.int16) - empty.pixels[top:bottom, left:right].astype(np.int16)
    )
    return difference.max(axis=2)


def box(
    shot, empty, region: tuple[int, int, int, int], threshold: float = DIFFERENT
) -> tuple[int, int, int, int] | None:
    """The box of what differs from the empty desktop in `region` by more than `threshold`: left, top, right, bottom. None when next
    to nothing does."""
    mask = gap(shot, empty, region) > threshold
    if int(mask.sum()) < NOISE:
        return None
    left, top = region[0], region[1]
    rows, columns = np.flatnonzero(mask.any(axis=1)), np.flatnonzero(mask.any(axis=0))
    return left + int(columns[0]), top + int(rows[0]), left + int(columns[-1]) + 1, top + int(rows[-1]) + 1


def strength(shot, empty, region: tuple[int, int, int, int]) -> float:
    """How much of itself a window shows in `region` on average, in the units of the same region of the whole window."""
    return float(gap(shot, empty, region).mean())


@dataclass(frozen=True)
class Pose:
    """What a frame shows of a window: its opacity, and the size and middle of the box it fills as shares of the window at rest."""

    opacity: float
    width: float | None
    height: float | None
    middle_x: float | None
    middle_y: float | None


class Reader:
    """Reads the pose of one window from frames. `rest` is the box the window fills at rest and `inner` a rectangle inside it that
    stays inside the window while it moves by a few percent of its size; `empty` and `rest_shot` are pictures of the desktop without
    the window and with it at rest, in `region`."""

    def __init__(
        self,
        empty,
        rest_shot,
        region,
        rest: tuple[int, int, int, int],
        inner: tuple[int, int, int, int],
        bar: int = 0,
    ):
        # `bar`: the rows at the top of the window that are its title bar. The bar is drawn at the size the compositor holds the
        # window at, while a client's own picture lags behind a size it was asked for on a busy machine, so the width of a window is
        # read from the bar when there is one.
        self.empty, self.region, self.rest, self.inner, self.bar = empty, region, rest, inner, bar
        self.whole = strength(rest_shot, empty, inner)
        assert self.whole > 0, f"the window shows nothing of itself in {inner}"
        self.rest_width, self.rest_height = rest[2] - rest[0], rest[3] - rest[1]

    def opacity(self, shot) -> float:
        return min(1.0, strength(shot, self.empty, self.inner) / self.whole)

    def pose(self, shot, *, still_inside: bool = True) -> Pose | None:
        """The pose in `shot`; None when the window shows nothing of itself. The size is left out for a window too faint to find the
        edge of, and the opacity is measured only while the window covers `inner` (`still_inside`)."""
        found = box(shot, self.empty, self.region, DIFFERENT * 0.5)
        if found is None:
            return None
        opacity = self.opacity(shot) if still_inside else 1.0
        if opacity < FAINT:
            return Pose(opacity, None, None, None, None)
        threshold = DIFFERENT * max(opacity, 0.25)
        found = box(shot, self.empty, self.region, threshold)
        if found is None:
            return Pose(opacity, None, None, None, None)
        left, top, right, bottom = found
        if right - left > self.rest_width * 1.3 or bottom - top > self.rest_height * 1.3:
            # A box much bigger than the window at rest has more in it than the window (the parent's title when a dialog goes).
            return Pose(opacity, None, None, None, None)
        if self.bar:
            barred = box(shot, self.empty, (self.region[0], top, self.region[2], top + self.bar), threshold)
            if barred is not None:
                left, right = barred[0], barred[2]
        return Pose(
            opacity,
            (right - left) / self.rest_width,
            (bottom - top) / self.rest_height,
            ((left + right) / 2 - (self.rest[0] + self.rest[2]) / 2) / self.rest_width,
            ((top + bottom) / 2 - (self.rest[1] + self.rest[3]) / 2) / self.rest_height,
        )


def build_poke(directory: Path) -> Path:
    """Compile `tests/lib/window-poke.c` (a client that opens a plain window and closes it a set time after its first frame) into
    `directory` and return the program."""
    directory.mkdir(parents=True, exist_ok=True)
    protocol = REPO / "tests" / "protocols" / "xdg-shell.xml"
    header, code = directory / "xdg-shell-client-protocol.h", directory / "xdg-shell-protocol.c"
    for kind, output in (("client-header", header), ("private-code", code)):
        subprocess.run(["wayland-scanner", kind, str(protocol), str(output)], check=True, capture_output=True)
    program = directory / "window-poke"
    flags = subprocess.run(
        ["pkg-config", "--cflags", "--libs", "wayland-client"], check=True, capture_output=True, text=True
    ).stdout.split()
    subprocess.run(
        ["cc", "-std=gnu11", "-O2", "-Wall", "-Wextra", "-Werror", "-I", str(directory),
         str(REPO / "tests" / "lib" / "window-poke.c"), str(code), "-o", str(program), *flags],
        check=True,
    )  # fmt: skip
    return program


def history(session) -> list[dict]:
    """The motions `window-motion` started, in order: `window`, `kind`, `at_ns` (`CLOCK_MONOTONIC`) and `millis`."""
    answer = session.gnoblinctl("--json", "plugin", "call", "window-motion::history").strip()
    value = json.loads(answer)
    if isinstance(value, dict):
        value = next((inner for inner in value.values() if isinstance(inner, str)), answer)
    return json.loads(value) if isinstance(value, str) else value


def started_at(entry: dict) -> float:
    """When a motion was written, on the clock of `time.monotonic()`."""
    return entry["at_ns"] / 1e9


Curve = Callable[[float], float]


def spread(curve: Curve, low: float, high: float) -> tuple[float, float]:
    """The least and the greatest value of `curve` between times `low` and `high`, by sampling: the curves are monotone between
    their kinks, so nine samples bound them."""
    values = [curve(low + (high - low) * step / 8) for step in range(9)]
    return min(values), max(values)


@dataclass
class Measured:
    """One measured value of a frame."""

    begin: float
    end: float
    frame_id: int
    name: str
    value: float


@dataclass(frozen=True)
class Track:
    """A value a motion moves along `curve` (time in seconds since the motion started, value) and how far a measured value may be from
    it, in the units of the value."""

    curve: Curve
    tolerance: float


def violations(measured: list[Measured], tracks: dict[str, Track], anchor: float, delay: float) -> list[str]:
    """The measured values that are off their curve when the motion started `delay` seconds after `anchor`."""
    found = []
    for item in measured:
        track = tracks[item.name]
        low, high = spread(track.curve, item.begin - anchor - delay - SLACK, item.end - anchor - delay + SLACK)
        if not low - track.tolerance <= item.value <= high + track.tolerance:
            found.append(
                f"#{item.frame_id} {item.name} at {item.end - anchor:+.3f} s is {item.value:.3f}, "
                f"the curve has {low:.3f}..{high:.3f} there"
            )
    return found


def fit(measured: list[Measured], tracks: dict[str, Track], anchor: float) -> tuple[float, list[str]]:
    """The delay (-0.1 to `LATENCY`; a time asked for is a little after the key that asked) at which the fewest values are off their curves, and the values that still are."""
    delays = [step / 100 for step in range(-10, round(LATENCY * 100) + 1, 2)]
    best = min(delays, key=lambda delay: (len(violations(measured, tracks, anchor, delay)), delay))
    return best, violations(measured, tracks, anchor, best)


def describe(measured: list[Measured], anchor: float) -> str:
    return ", ".join(f"[{m.end - anchor:+.3f} #{m.frame_id} {m.name} {m.value:.2f}]" for m in measured)


def ease_out_expo(t: float) -> float:
    t = min(1.0, max(0.0, t))
    return 1.0 if t >= 1.0 else 1.0 - 2.0 ** (-10.0 * t)


def ease_out_quad(t: float) -> float:
    t = min(1.0, max(0.0, t))
    return 1.0 - (1.0 - t) ** 2


def ease_out_cubic(t: float) -> float:
    t = min(1.0, max(0.0, t))
    return 1.0 - (1.0 - t) ** 3
