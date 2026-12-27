"""What a card does between the frames the compositor presents: whether its size, its picture and its content agree in each one, and
how evenly the frames come.

A buffer node shows a picture stretched over its rectangle, so a card is right in a frame only when the picture on the node was
drawn for the node's size. Two readings tell that apart:

- The frames: with `BINGUX_SHELL_PROBE=1` the host stamps every picture with its own width and height in pixels
  (`shell/host/src/probe.rs`). `marks` reads the stamp back out of a frame, `extent` reads the card's rectangle out of the same
  frame, and `Reading.agrees` compares them: a card shows the picture of its size, or it does not.
- The log: with `BINGUX_SHELL_TIMING=1` the host says what it wrote and in which turn (`shell-write`). Everything of one turn leaves in
  one transaction, so `states` gives the node's size and picture as the compositor has them after each turn.

The frames show what a person sees; the log shows what the plugin sent and when. A frame that disagrees where the log says the
plugin sent one transaction means the compositor did not apply it as one.
"""

from __future__ import annotations

import re
import statistics
from dataclasses import dataclass, field

import numpy as np

MAGIC = (0xA5, 0x5A, 0xC3)
# The mark's first pixel, in the picture's own pixels, and what follows it (`probe::mark`).
MARK_AT = (60, 6)
WRITE = re.compile(r"shell-write turn=(\d+) mono_us=(\d+) node=(\d+) (picture|size)=(\d+)x(\d+)(?: scale=([\d.]+))?")
POPUP = re.compile(r"shell-popup node=(\d+) name=(\S*)(?: size=(\d+)x(\d+))?")


@dataclass(frozen=True)
class Mark:
    """A picture's stamp as a frame shows it: where its first pixel is, and the picture's size in pixels."""

    x: int
    y: int
    width: int
    height: int


def marks(pixels: np.ndarray) -> list[Mark]:
    """Every stamp that shows unstretched in `pixels` (an RGB frame): the magic pixel, then the size and its checks."""
    red, green, blue = (pixels[..., channel] for channel in range(3))
    found = []
    for y, x in np.argwhere((red == MAGIC[0]) & (green == MAGIC[1]) & (blue == MAGIC[2])):
        row = pixels[y, x : x + 4, :3]
        if row.shape[0] < 4:
            continue
        wh, wl, hh = (int(v) for v in row[1])
        hl, total, check = (int(v) for v in row[2])
        if check != 0x3C or tuple(int(v) for v in row[3]) != (0x5A, 0xA5, 0x3C) or total != (wh + wl + hh + hl) & 0xFF:
            continue
        found.append(Mark(int(x), int(y), (wh << 8) | wl, (hh << 8) | hl))
    return found


def extent(blank: np.ndarray, pixels: np.ndarray, tolerance: int = 6) -> tuple[int, int, int, int] | None:
    """The bounding box (left, top, right, bottom) of what differs between the empty screen and a frame, or None."""
    difference = np.abs(blank[..., :3].astype(np.int16) - pixels[..., :3].astype(np.int16)).max(axis=-1) > tolerance
    rows, columns = np.where(difference)
    if rows.size == 0:
        return None
    return int(columns.min()), int(rows.min()), int(columns.max()) + 1, int(rows.max()) + 1


@dataclass
class Reading:
    """One presented frame: when, the card's rectangle in it (device pixels) and the picture stamp inside that rectangle."""

    begin: float
    end: float
    box: tuple[int, int, int, int] | None
    mark: Mark | None

    @property
    def size(self) -> tuple[int, int] | None:
        return None if self.box is None else (self.box[2] - self.box[0], self.box[3] - self.box[1])

    def error(self) -> int | None:
        """How far the card is from being its picture scaled evenly, in pixels: its width against the picture's width at the scale its
        height gives, and where the stamp lies in the card against where that scale puts it. None where the frame cannot say (no
        card, or a stamp the stretch has blurred past reading, which `unreadable` counts)."""
        if self.box is None or self.mark is None:
            return None
        width, height = self.size or (0, 0)
        scale = height / self.mark.height
        placed = (self.mark.x - self.box[0], self.mark.y - self.box[1])
        return round(
            max(
                abs(width - self.mark.width * scale),
                abs(placed[0] - MARK_AT[0] * scale),
                abs(placed[1] - MARK_AT[1] * scale),
            )
        )

    def agrees(self, slack: int = 3) -> bool | None:
        """Whether the picture on the card was drawn for the card's size in this frame (a card that a motion scales evenly agrees)."""
        error = self.error()
        return None if error is None else error <= slack

    @property
    def scale(self) -> float | None:
        """How much bigger the card is than its picture: 1 at rest, other than 1 only while a motion scales it."""
        if self.box is None or self.mark is None:
            return None
        return (self.size or (0, 0))[1] / self.mark.height

    @property
    def unreadable(self) -> bool:
        """A card with no stamp: it is big enough to carry one, and the compositor did not show one unstretched."""
        return self.box is not None and self.mark is None and min(self.size or (0, 0)) > MARK_AT[0] + 16


def read(frames, blank: np.ndarray, region: tuple[int, int, int, int] | None = None) -> list[Reading]:
    """The reading of every frame. `region` (left, top, right, bottom) limits the card's search to part of the screen."""
    readings = []
    for frame in frames:
        pixels = frame.shot.pixels
        if region is not None:
            left, top, right, bottom = region
            box = extent(blank[top:bottom, left:right], pixels[top:bottom, left:right])
            if box is not None:
                box = (box[0] + left, box[1] + top, box[2] + left, box[3] + top)
        else:
            box = extent(blank, pixels)
        inside = [
            mark
            for mark in marks(pixels)
            if box is not None and box[0] <= mark.x < box[2] and box[1] <= mark.y < box[3]
        ]
        readings.append(Reading(frame.begin, frame.end, box, inside[0] if inside else None))
    return readings


@dataclass(frozen=True)
class Write:
    """One line of `shell-write`: a size or a picture the host wrote to a node."""

    turn: int
    at: float
    node: int
    kind: str
    width: int
    height: int
    scale: float | None


def writes(lines: list[str]) -> list[Write]:
    found = []
    for line in lines:
        match = WRITE.search(line)
        if match:
            turn, micros, node, kind, width, height, scale = match.groups()
            found.append(
                Write(
                    int(turn),
                    int(micros) / 1e6,
                    int(node),
                    kind,
                    int(width),
                    int(height),
                    float(scale) if scale else None,
                )
            )
    return found


def popups(lines: list[str]) -> dict[int, tuple[str, tuple[int, int] | None]]:
    """The popups the host made: node → (name, size at opening)."""
    found = {}
    for line in lines:
        match = POPUP.search(line)
        if match:
            node, name, width, height = match.groups()
            found[int(node)] = (name, (int(width), int(height)) if width else None)
    return found


@dataclass
class State:
    """A node as the compositor has it after one turn of the plugin: the size written and the picture written."""

    turn: int
    at: float
    size: tuple[int, int] | None
    picture: tuple[int, int] | None
    scale: float

    @property
    def agrees(self) -> bool | None:
        if self.size is None or self.picture is None:
            return None
        return all(abs(pixels - side * self.scale) <= 1 for pixels, side in zip(self.picture, self.size, strict=True))


def states(written: list[Write], node: int, opened: tuple[int, int] | None = None) -> list[State]:
    """The node's state after each turn that wrote to it, from the turn's last `size` and `picture`."""
    size = opened
    picture: tuple[int, int] | None = None
    scale = 1.0
    out: list[State] = []
    turns: dict[int, list[Write]] = {}
    for write in written:
        if write.node == node:
            turns.setdefault(write.turn, []).append(write)
    for turn in sorted(turns):
        for write in turns[turn]:
            if write.kind == "size":
                size = (write.width, write.height)
            else:
                picture = (write.width, write.height)
                scale = write.scale or scale
        out.append(State(turn, max(write.at for write in turns[turn]), size, picture, scale))
    return out


@dataclass
class Cadence:
    """How evenly things came, in milliseconds."""

    count: int
    p50: float = 0.0
    p90: float = 0.0
    worst: float = 0.0
    values: list[float] = field(default_factory=list, repr=False)


def cadence(times: list[float]) -> Cadence:
    """The gaps between successive `times` (seconds), in milliseconds."""
    gaps = [(later - earlier) * 1000 for earlier, later in zip(times, times[1:], strict=False)]
    if not gaps:
        return Cadence(len(times))
    ordered = sorted(gaps)
    return Cadence(
        len(times),
        statistics.median(gaps),
        ordered[min(len(ordered) - 1, int(0.9 * len(ordered)))],
        max(gaps),
        gaps,
    )


def summary(readings: list[Reading], written: list[Write], node: int, opened: tuple[int, int] | None = None) -> dict:
    """The numbers of one scenario: what the frames show, what the log says, how evenly each came."""
    seen = [reading for reading in readings if reading.box is not None]
    judged = [reading for reading in seen if reading.agrees() is not None]
    bad = [reading for reading in judged if not reading.agrees()]
    unreadable = [reading for reading in seen if reading.unreadable]
    turns = states(written, node, opened)
    judged_turns = [state for state in turns if state.agrees is not None]
    out_of_step = [state for state in judged_turns if not state.agrees]
    frame_gaps = cadence([(reading.begin + reading.end) / 2 for reading in seen])
    turn_gaps = cadence([state.at for state in turns])
    heights = [reading.size[1] for reading in seen if reading.size]
    steps = [abs(later - earlier) for earlier, later in zip(heights, heights[1:], strict=False) if later != earlier]
    return {
        "frames": len(readings),
        "frames_with_card": len(seen),
        "frames_judged": len(judged),
        "frames_disagreeing": len(bad),
        "frames_unreadable": len(unreadable),
        "worst_frame_error_px": max((r.error() or 0 for r in judged), default=0),
        "frames_scaled_by_motion": len([r for r in judged if abs((r.scale or 1.0) - 1.0) > 0.01]),
        "turns_written": len(turns),
        "turns_judged": len(judged_turns),
        "turns_out_of_step": len(out_of_step),
        "frame_gap_ms": {
            "p50": round(frame_gaps.p50, 1),
            "p90": round(frame_gaps.p90, 1),
            "worst": round(frame_gaps.worst, 1),
        },
        "turn_gap_ms": {
            "p50": round(turn_gaps.p50, 1),
            "p90": round(turn_gaps.p90, 1),
            "worst": round(turn_gaps.worst, 1),
        },
        "height_step_px": {
            "p50": statistics.median(steps) if steps else 0,
            "worst": max(steps) if steps else 0,
            "count": len(steps),
        },
    }
