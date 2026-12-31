"""How a motion ran, read from the logs of a session: the pictures a plugin wrote, the frames the compositor presented and the
steps of the animation clock, on one clock (`CLOCK_MONOTONIC`, which `time.monotonic()` reads).

Three lines are read:

- `shell-write turn=N mono_us=T node=ID picture=WxH scale=S render_us=R damage_px=D`, from the shell host (`BINGUX_SHELL_TIMING=1`,
  on in every session): a picture written to a node, what it took to paint and how many pixels it holds that changed.
- `frame-probe output=O seq=N presented_us=T interval_us=I draw_us=D missed=M`, from `tests/desktop/plugins/frame-probe`
  (`BINGUX_FRAME_PROBE=1`): a frame that reached the screen.
- `anim mono_us=T pid=P tid=T run=N wall_us=W counted_us=C index_ms=I finished=F`, from every process that runs bingux-ui
  (`BINGUX_ANIM_PROBE=1`): one step of an animation's clock.
- `effect mono_us=T pid=P node=N property=NAME ms=D`, from the shell host (`BINGUX_ANIM_PROBE=1`): a motion the compositor plays
  (a timed write: a panel sliding, a toast coming in), which steps no animation clock of its own. `anim-probe mono_us=T pid=P tid=T`
  says that a root installed the probe, so a log with no steps tells a plugin that heard none from one that was not listening.

`summarise` says, for a window of time, how evenly each came and whether the animation's clock followed the wall clock.
"""

from __future__ import annotations

import re
import statistics
from dataclasses import dataclass

WRITE = re.compile(
    r"shell-write turn=(\d+) mono_us=(\d+) node=(\d+) picture=(\d+)x(\d+) scale=([\d.]+)(?: render_us=(\d+) damage_px=(\d+))?"
)
FRAME = re.compile(r"frame-probe output=(\d+) seq=(\d+) presented_us=(\d+) interval_us=(\d+) draw_us=(\d+) missed=(\d)")
ANIM = re.compile(
    r"anim mono_us=(\d+) pid=(\d+) tid=(\d+) run=(\d+) wall_us=(\d+) counted_us=(\d+) index_ms=(\d+) finished=(\d)"
)
EFFECT = re.compile(r"effect mono_us=(\d+) pid=(\d+) node=(\d+) property=(\S+) ms=(\d+)")
PROBE = re.compile(r"anim-probe mono_us=(\d+) pid=(\d+) tid=(\d+)")


@dataclass(frozen=True)
class Write:
    at: float  # seconds
    node: int
    width: int
    height: int
    render_us: int | None
    damage_px: int | None


@dataclass(frozen=True)
class Frame:
    at: float
    sequence: int
    interval_us: int
    draw_us: int
    missed: bool


@dataclass(frozen=True)
class Step:
    at: float
    thread: int
    run: int
    wall_us: int
    counted_us: int
    index_ms: int
    finished: bool


def writes(lines: list[str]) -> list[Write]:
    found = []
    for line in lines:
        if match := WRITE.search(line):
            _turn, at, node, width, height, _scale, render, damage = match.groups()
            found.append(
                Write(
                    int(at) / 1e6,
                    int(node),
                    int(width),
                    int(height),
                    int(render) if render else None,
                    int(damage) if damage else None,
                )
            )
    return found


def frames(lines: list[str]) -> list[Frame]:
    found = []
    for line in lines:
        if match := FRAME.search(line):
            _output, sequence, at, interval, draw, missed = match.groups()
            found.append(Frame(int(at) / 1e6, int(sequence), int(interval), int(draw), missed == "1"))
    return found


def steps(lines: list[str]) -> list[Step]:
    found = []
    for line in lines:
        if match := ANIM.search(line):
            at, _pid, thread, run, wall, counted, index, finished = match.groups()
            found.append(
                Step(int(at) / 1e6, int(thread), int(run), int(wall), int(counted), int(index), finished == "1")
            )
    return found


@dataclass(frozen=True)
class Effect:
    at: float  # seconds
    node: int
    property: str
    ms: int


def effects(lines: list[str]) -> list[Effect]:
    found = []
    for line in lines:
        if match := EFFECT.search(line):
            at, _pid, node, name, ms = match.groups()
            found.append(Effect(int(at) / 1e6, int(node), name, int(ms)))
    return found


def probes(lines: list[str]) -> int:
    """How many roots installed the animation probe."""
    return sum(1 for line in lines if PROBE.search(line))


def spread(values: list[float]) -> dict:
    """Count, median, 90th percentile and largest of `values`."""
    if not values:
        return {"n": 0}
    ordered = sorted(values)
    return {
        "n": len(ordered),
        "median": round(statistics.median(ordered), 2),
        "p90": round(ordered[min(len(ordered) - 1, int(0.9 * len(ordered)))], 2),
        "max": round(ordered[-1], 2),
    }


def gaps_ms(times: list[float]) -> list[float]:
    return [(b - a) * 1000.0 for a, b in zip(times, times[1:])]


def summarise(
    window: tuple[float, float],
    written: list[Write],
    presented: list[Frame],
    stepped: list[Step],
    node: int | None = None,
    played: list[Effect] | None = None,
) -> dict:
    """What happened in `window` (seconds of CLOCK_MONOTONIC).

    - `writes`: the pictures written (of `node` when it is given), the gaps between them in milliseconds, what a picture took to
      paint and how many pixels each said had changed.
    - `presented`: the frames the compositor presented, their gaps and how many missed a refresh.
    - `ticks`: the animation clock's steps, the time between them (`wall_ms`), what they counted (`counted_ms`), and `rate`, the
      clock's advance over the wall time from the first step that counted to the last (1.0 is a clock that keeps time).
    - `effects`: the motions the compositor played that were asked for in the window (a panel sliding, a toast coming in), which
      step no clock: how many, by property, and for how long each was asked.
    """
    start, end = window
    mine = [w for w in written if start <= w.at <= end and (node is None or w.node == node)]
    shown = [f for f in presented if start <= f.at <= end]
    ticks = [s for s in stepped if start <= s.at <= end]
    result: dict = {"window_s": round(end - start, 3)}
    result["writes"] = {
        "count": len(mine),
        "gap_ms": spread(gaps_ms([w.at for w in mine])),
        "render_ms": spread([w.render_us / 1000.0 for w in mine if w.render_us is not None]),
        "damage_px": spread([float(w.damage_px) for w in mine if w.damage_px is not None]),
    }
    result["presented"] = {
        "count": len(shown),
        "gap_ms": spread(gaps_ms([f.at for f in shown])),
        "missed": sum(f.missed for f in shown),
        "skipped_between_reports": sum(max(0, b.sequence - a.sequence - 1) for a, b in zip(shown, shown[1:])),
    }
    runs: dict[tuple[int, int], list[Step]] = {}
    for step in ticks:
        runs.setdefault((step.thread, step.run), []).append(step)
    long_runs = [run for run in runs.values() if len(run) >= 4]
    result["ticks"] = {
        "steps": len(ticks),
        "runs": len(runs),
        "wall_ms": spread([s.wall_us / 1000.0 for s in ticks if s.wall_us]),
        "counted_ms": spread([s.counted_us / 1000.0 for s in ticks if s.counted_us]),
        "capped": sum(1 for s in ticks if s.counted_us and s.wall_us > s.counted_us * 1.05 + 1000),
    }
    rates = []
    for run in long_runs:
        counting = [s for s in run if s.counted_us]
        if len(counting) >= 2:
            wall = (counting[-1].at - counting[0].at) * 1000.0
            clock = counting[-1].index_ms - counting[0].index_ms
            if wall > 0:
                rates.append(clock / wall)
    result["ticks"]["rate"] = spread(rates)
    asked = [e for e in (played or []) if start <= e.at <= end]
    by_property: dict[str, int] = {}
    for effect in asked:
        by_property[effect.property] = by_property.get(effect.property, 0) + 1
    result["effects"] = {"count": len(asked), "by_property": by_property, "ms": spread([float(e.ms) for e in asked])}
    return result
