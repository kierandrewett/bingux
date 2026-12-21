#!/usr/bin/env python3
"""Measures the `hello` plugin of shell/plugins/hello in a headless Gnoblin session.

    GNOBLIN_PREFIX=PREFIX BINGUX_SHELL_TARGET=shell/target tests/desktop/shell-measure.py \\
        [--renderer software|gles] [--scale 1|2] [--rounds 10] [--out FILE.json]

What it reports, for one renderer and one output scale:

* the resident memory (`VmRSS`) of the compositor process (the plugin is a library in it) when idle, after the first popup opened, and after the last one
  closed, read from /proc;
* for the bar (2560x64 pixels when the output is 1280 wide at scale 2) and the popup (400x600 logical pixels), the time
  `Content::render` took per picture (`render_us`) and the time from the end of that render to the next frame the compositor
  reported presented (`after_write_us`), with the compositor's own `frame_last_draw_ms` for that frame. Each is the median
  and the largest of the rounds.

`after_write_us` is the time to the first presented frame after the write, as the plugin's `frame_sequence` listener hears
it. It includes the compositor's draw, its present and the message back, and is the picture's own only if nothing else
changed meanwhile. The bar is a bingux-ui menu button on a bingux-ui root, and the popup is the menu it opens (16 rows with
long labels, so about 400x600 logical pixels): the renders are bingux-ui frames, not placeholders.
"""

from __future__ import annotations

import argparse
import json
import re
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from bxdesktop import Session, Stack  # noqa: E402
from bxdesktop.kdl import Block, SessionConfig, native_plugin  # noqa: E402
from bxdesktop.session import processes_in_namespace  # noqa: E402

WRITE = re.compile(
    r"hello-probe: write (\w+) (\d+)x(\d+) damage_rects=(\d+) render_us=(\d+) layout_us=(\d+) paint_us=(\d+) compare_us=(\d+)"
)
SHOWN = re.compile(r"hello-probe: shown (\w+) after_write_us=(\d+) compositor_draw_ms=([0-9.]+|NaN)")


def rss_kib(pid: int) -> int:
    for line in Path(f"/proc/{pid}/status").read_text().splitlines():
        if line.startswith("VmRSS:"):
            return int(line.split()[1])
    return 0


def hello_pid(session: Session) -> int:
    """The compositor's process: `hello` is a library in it, so its memory is the compositor's."""
    best = (0, 0)
    for pid in processes_in_namespace(session.namespaces.get("pid")):
        try:
            words = Path(f"/proc/{pid}/cmdline").read_bytes().split(b"\0")
        except OSError:
            continue
        if (
            words
            and Path(words[0].decode(errors="replace")).name == "gnoblin"
            and "--config" in " ".join(word.decode(errors="replace") for word in words)
        ):
            best = max(best, (rss_kib(pid), pid))
    if not best[1]:
        raise SystemExit("the compositor is not running in the session")
    return best[1]


def summarise(values: list[float]) -> dict:
    if not values:
        return {"n": 0}
    ordered = sorted(values)

    def percentile(share: float) -> float:
        return ordered[min(len(ordered) - 1, int(share * len(ordered)))]

    return {
        "n": len(values),
        "median": statistics.median(values),
        "p90": percentile(0.90),
        "p99": percentile(0.99),
        "max": ordered[-1],
    }


def uptime() -> str:
    """`uptime`'s line: the load average of the box the run is on, which every number of a run needs beside it."""
    return subprocess.run(["uptime"], capture_output=True, text=True, check=False).stdout.strip()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--renderer", default="software", choices=("software", "gles", "vulkan"))
    parser.add_argument("--scale", type=int, default=1, choices=(1, 2))
    parser.add_argument("--rounds", type=int, default=10)
    parser.add_argument("--mode", help="the output's mode, WxH (the output's logical size is that over --scale)")
    parser.add_argument("--bar-height", type=int, default=32, help="the bar's logical height")
    parser.add_argument("--out", type=Path)
    args = parser.parse_args()

    stack = Stack.discover(desktop="plugins")
    hello = stack.shell_plugin("bingux-shell-hello")
    if hello is None:
        raise SystemExit("bingux-shell-hello is not built (set BINGUX_SHELL_TARGET)")
    config = SessionConfig(
        renderer=args.renderer,
        plugins=(
            Block("safe-areas", switch=True),
            native_plugin("hello", hello, menu_items=16, menu_wide=True, probe=True, bar_height=args.bar_height),
        ),
    )
    artefacts = Path(tempfile.mkdtemp(prefix="shell-measure-"))
    result: dict = {
        "renderer": args.renderer,
        "scale": args.scale,
        "rounds": args.rounds,
        "artefacts": str(artefacts),
        "uptime_before": uptime(),
    }
    with Session(stack, artefacts, name="measure", desktop="plugins", config=config, services=()) as desktop:
        if args.scale != 1 or args.mode:
            output = desktop._objects("output")[0]["id"]
            settings = [f"scale={args.scale}"] + ([f"mode={args.mode}@60.000"] if args.mode else [])
            desktop.gnoblinctl("output", "call", str(output), "apply", *settings)
            time.sleep(1.5)
            desktop.relayout()
        left, top, width, height = desktop.size
        result["output_logical"] = [width, height]
        pid = hello_pid(desktop)
        time.sleep(2.0)
        result["rss_kib"] = {"idle": rss_kib(pid)}
        button = (left + 56, top + 16)
        for round_ in range(args.rounds):
            desktop.click(*button)
            time.sleep(0.6)
            if round_ == 0:
                result["rss_kib"]["popup_open"] = rss_kib(pid)
            desktop.key("Escape")
            time.sleep(0.6)
        result["rss_kib"]["after_close"] = rss_kib(pid)
        time.sleep(5.0)
        result["rss_kib"]["after_close_5s"] = rss_kib(pid)
        log = desktop.gnoblinctl("log", "--plugin", "hello", "--limit", "100000", check=False)
        if "hello-probe" not in log:
            log = desktop.tail("gnoblin.log", 100000)
        desktop.screenshot("measure-final")
        result["log_lines"] = log.count("hello-probe")
        result["uptime_after"] = uptime()
    lines = log.splitlines()
    sized = [
        (index, match.group(1), f"{match.group(2)}x{match.group(3)}")
        for index, line in enumerate(lines)
        if (match := WRITE.search(line))
    ]
    bar_sizes = [size for _, label, size in sized if label == "bar"]
    # The mode and scale change reshape the bar once; only the writes after the bar has its final size are timed.
    start = (
        next((index for index, label, size in sized if label == "bar" and size == bar_sizes[-1]), 0) if bar_sizes else 0
    )
    writes: dict[str, list[float]] = {}
    sizes: dict[str, str] = {}
    for line in lines[start:]:
        if match := WRITE.search(line):
            label, w, h, _, render, layout, paint, compare = match.groups()
            sizes[label] = f"{w}x{h}"
            writes.setdefault(f"{label}:render_us", []).append(float(render))
            writes.setdefault(f"{label}:layout_us", []).append(float(layout))
            writes.setdefault(f"{label}:paint_us", []).append(float(paint))
            writes.setdefault(f"{label}:compare_us", []).append(float(compare))
        elif match := SHOWN.search(line):
            label, after, drew = match.groups()
            writes.setdefault(f"{label}:after_write_us", []).append(float(after))
            if drew != "NaN":
                writes.setdefault(f"{label}:compositor_draw_ms", []).append(float(drew))
    result["pictures"] = sizes
    result["timings"] = {key: summarise(values) for key, values in sorted(writes.items())}
    text = json.dumps(result, indent=2)
    print(text)
    if args.out:
        args.out.write_text(text + "\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
