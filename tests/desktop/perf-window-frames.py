#!/usr/bin/env python3
"""What the window frames cost the compositor's plugin thread, with 1, 5 and 20 windows at output scale 1 and 2
(design/surfaces/window-frames.md, "Performance").

    BINGUX_SHELL_TARGET=... GNOBLIN_PREFIX=... python3 perf-window-frames.py OUT.md [--renderer software|gles]

The frames are drawn on the one thread every native plugin shares, whose budget is 5 ms of CPU a turn. For each case this starts a
session with only the plugin on and `BINGUX_SHELL_TIMING=1`, opens the windows (foot terminals, in a grid so that none covers
another's bar), and reads the plugin's own turn lines from the compositor's log:

    root build    the `window-frames-turn` of the callback that made a window's frame: the bar's root built and laid out once
    first frame   the CPU time of the `shell-turn` that painted that bar for the first time, picture write apart
    resize step   a drag of one window's corner across 25 pointer steps: each step is one new size and one repaint of that bar
    refocus       a click on each other window in turn, so one window loses the keyboard and one gains it: the CPU time of the
                  turns the click caused (the callbacks and the paints), picture writes apart
    memory        the compositor's resident set, grown by the windows, divided by their number

Times are CPU time of the plugin thread in microseconds (median and largest over the windows or the steps). On a busy machine the
figures are upper bounds: say so where they are quoted. The table is written to OUT.md and printed.
"""

from __future__ import annotations

import argparse
import json
import statistics
import sys
import time
from pathlib import Path

from bxdesktop import Session, Stack
from bxdesktop.kdl import Block, SessionConfig, native_plugin

FRAME = 33
CASES = [(scale, count) for scale in (1.0, 2.0) for count in (1, 5, 20)]


def field(line: str, key: str) -> int:
    return int(line.split(f"{key}=", 1)[1].split()[0])


def paint_cpu(line: str) -> int:
    return field(line, "cpu_us") - (field(line, "write_cpu_us") if "write_cpu_us=" in line else 0)


def turns_since(log: Path, mark: int) -> tuple[list[str], list[str]]:
    """The plugin's callback turns and the host's painting turns written to the log after byte `mark`. A callback over the budget is
    logged as `shell: slow turn` and not as a `window-frames-turn` line: both are its turns."""
    text = log.read_bytes()[mark:].decode(errors="replace")
    lines = text.splitlines()
    callbacks = [
        line
        for line in lines
        if "window-frames-turn" in line or ("shell: slow turn" in line and "window-frames turn=" in line)
    ]
    painting = [line for line in lines if "shell-turn " in line and field(line, "painted") > 0]
    return callbacks, painting


def compositor_rss(session: Session) -> int:
    """The resident set of the compositor in kilobytes: the largest of the session's `gnoblin` processes (the guardian that starts
    it is another, and small)."""
    sizes = []
    for pid in session._namespace_pids():
        try:
            if Path(f"/proc/{pid}/comm").read_text().strip().startswith("gnoblin"):
                for line in Path(f"/proc/{pid}/status").read_text().splitlines():
                    if line.startswith("VmRSS:"):
                        sizes.append(int(line.split()[1]))
        except OSError:
            continue
    if not sizes:
        raise SystemExit("the compositor's process was not found")
    return max(sizes)


def status(session: Session) -> dict:
    answer = session.gnoblinctl("--json", "plugin", "call", "window-frames::status").strip()
    value = json.loads(answer)
    if isinstance(value, dict):
        value = next((inner for inner in value.values() if isinstance(inner, str)), answer)
    return json.loads(value) if isinstance(value, str) else value


def place(session: Session, rules: list[tuple[str, int, int]]) -> None:
    config = session.root / "home" / ".config" / "gnoblin" / "config.kdl"
    lines = ["window-rules {"]
    for name, x, y in rules:
        lines += [
            f'    rule "place-{name}" {{',
            f'        match app-id="{name}"',
            f"        position {x} {y - FRAME}",
            "        size 340 170",
            "    }",
        ]
    lines.append("}")
    config.write_text(config.read_text() + "\n" + "\n".join(lines) + "\n")
    session.gnoblinctl("config", "reload")
    time.sleep(0.8)


def case(stack: Stack, out: Path, renderer: str, scale: float, count: int) -> dict:
    plugin = stack.shell_plugin("bingux-shell-window-frames")
    if plugin is None:
        raise SystemExit(
            "bingux-shell-window-frames is not built (release): cargo build --release -p bingux-shell-window-frames"
        )
    config = SessionConfig(
        renderer=renderer,
        plugins=(Block("window-frames", switch=False), native_plugin("bingux-window-frames", plugin)),
    )
    name = f"perf-{scale:g}x-{count}"
    session = Session(
        stack,
        out / name,
        name=name,
        desktop="plugins",
        config=config,
        services=(),
        env={
            "BINGUX_COLOR_SCHEME": "prefer-dark",
            "BINGUX_ACCENT": "blue",
            "BINGUX_REDUCED_MOTION": "1",
            "BINGUX_SHELL_TIMING": "1",
        },
    )
    session.start()
    try:
        session.wait_until(
            lambda: any(
                r["name"] == "bingux-window-frames" and r["state"] == "running"
                for r in session._gnoblin_json("plugin", "list")
            ),
            30,
            "the plugin",
        )
        output = session._objects("output")[0]["id"]
        mode = "3840x2160@60.000" if scale == 2 else "1920x1080@60.000"
        session.gnoblinctl("output", "call", str(output), "apply", f"mode={mode}", f"scale={scale:g}")
        session.relayout()
        time.sleep(1.0)
        log = session.log_path("gnoblin.log")
        grid = [(f"w{at}", 40 + (at % 5) * 370, 80 + (at // 5) * 230) for at in range(count)]
        place(session, grid)
        time.sleep(1.0)
        before = compositor_rss(session)
        builds: list[int] = []
        firsts: list[int] = []
        clients = []
        for name_, x, y in grid:
            mark = log.stat().st_size
            clients.append(
                session.launch(
                    ["foot", "-T", f"window {name_}", "-a", name_, "-W", "40x8", "sleep", "600"],
                    title=f"window {name_}",
                )
            )
            session.wait_until(
                lambda: any(f["app_id"] == name_ for f in status(session)["frames"]) or None, 15, "a frame"
            )
            time.sleep(1.2)
            callbacks, painting = turns_since(log, mark)
            syncs = [field(line, "cpu_us") for line in callbacks if "turn=sync" in line]
            builds.append(max(syncs, default=0))
            # The first paint of the new bar is the first turn that painted after its frame was made; the windows already open
            # repaint nothing, so the painting turns of this stretch are the new bar's and the focus change of the one before it.
            firsts.append(max((paint_cpu(line) for line in painting), default=0))
        time.sleep(1.0)
        after = compositor_rss(session)
        # A resize step: drag the last window's bottom right corner.
        frames = {f["app_id"]: f for f in status(session)["frames"]}
        last = frames[grid[-1][0]]
        window = last["content"]
        handle = last["handles"][7]
        start_at = (
            int(window["x"] + handle["x"] + handle["width"] / 2),
            int(window["y"] + handle["y"] + handle["height"] / 2),
        )
        session.click(int(window["x"]) + 100, int(window["y"]) - FRAME // 2, settle=0.4)
        mark = log.stat().st_size
        session.drag(start_at, (start_at[0] + 60, start_at[1] + 40), steps=25)
        time.sleep(0.8)
        _, resize = turns_since(log, mark)
        resize_cpu = [paint_cpu(line) for line in resize]
        # A refocus: click each of the other windows in turn.
        refocus: list[int] = []
        for name_, x, y in grid[:-1] or grid:
            mark = log.stat().st_size
            session.click(x + 100, y + 80, settle=0.7)
            callbacks, painting = turns_since(log, mark)
            refocus.append(sum(paint_cpu(line) for line in callbacks + painting))
        return {
            "scale": scale,
            "windows": count,
            "build_median": int(statistics.median(builds)),
            "build_max": max(builds),
            "first_median": int(statistics.median(firsts)),
            "first_max": max(firsts),
            "resize_median": int(statistics.median(resize_cpu)) if resize_cpu else 0,
            "resize_max": max(resize_cpu, default=0),
            "refocus_median": int(statistics.median(refocus)) if refocus else 0,
            "refocus_max": max(refocus, default=0),
            "kb_per_window": int((after - before) / count),
            "slow_turns": log.read_text(errors="replace").count("shell: slow turn"),
        }
    finally:
        session.stop()


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path, help="the markdown file to write")
    parser.add_argument("--renderer", default="software")
    args = parser.parse_args()
    stack = Stack.discover(desktop="plugins")
    scratch = args.out.with_suffix("")
    scratch.mkdir(parents=True, exist_ok=True)
    rows = [case(stack, scratch, args.renderer, scale, count) for scale, count in CASES]
    lines = [
        f"Renderer `{args.renderer}`. CPU time of the plugin thread in microseconds, median / largest.",
        "",
        "| Scale | Windows | Root build | First frame | Resize step | Refocus | Memory for each root | Slow turns |",
        "| ----- | ------- | ---------- | ----------- | ----------- | ------- | -------------------- | ---------- |",
    ]
    for row in rows:
        lines.append(
            f"| {row['scale']:g}x | {row['windows']} | {row['build_median']} / {row['build_max']} | "
            f"{row['first_median']} / {row['first_max']} | {row['resize_median']} / {row['resize_max']} | "
            f"{row['refocus_median']} / {row['refocus_max']} | {row['kb_per_window'] / 1024:.1f} MB | {row['slow_turns']} |"
        )
    args.out.write_text("\n".join(lines) + "\n")
    print(args.out.read_text())
    return 0


if __name__ == "__main__":
    sys.exit(main())
