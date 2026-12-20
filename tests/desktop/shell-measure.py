#!/usr/bin/env python3
"""Measures the `hello` plugin of shell/plugins/hello in a headless Gnoblin session.

    GNOBLIN_PREFIX=PREFIX BINGUX_SHELL_TARGET=shell/target tests/desktop/shell-measure.py \\
        [--renderer software|gles] [--scale 1|2] [--rounds 10] [--out FILE.json]

What it reports, for one renderer and one output scale:

* the resident memory (`VmRSS`) of the plugin process when idle, after the first popup opened, and after the last one
  closed, read from /proc;
* for the bar (2560x64 pixels when the output is 1280 wide at scale 2) and the popup (400x600 logical pixels), the time
  `Content::render` took per picture (`render_us`) and the time from the end of that render to the next frame the compositor
  reported presented (`after_write_us`), with the compositor's own `frame_last_draw_ms` for that frame. Each is the median
  and the largest of the rounds.

`after_write_us` is the time to the first presented frame after the write, as the plugin's `frame_sequence` listener hears
it. It includes the compositor's draw, its present and the message back, and is the picture's own only if nothing else
changed meanwhile. The renders are of the host's `Placeholder` content, a fill and rectangles: they say what the host and
the transport cost, not what a bingux-ui frame costs.
"""

from __future__ import annotations

import argparse
import json
import re
import statistics
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from bxdesktop import Session, Stack  # noqa: E402
from bxdesktop.kdl import Block, SessionConfig, program_plugin  # noqa: E402
from bxdesktop.session import processes_in_namespace  # noqa: E402

WRITE = re.compile(r"hello-probe: write (\w+) (\d+)x(\d+) damage_rects=(\d+) render_us=(\d+)")
SHOWN = re.compile(r"hello-probe: shown (\w+) after_write_us=(\d+) compositor_draw_ms=([0-9.]+|NaN)")


def rss_kib(pid: int) -> int:
    for line in Path(f"/proc/{pid}/status").read_text().splitlines():
        if line.startswith("VmRSS:"):
            return int(line.split()[1])
    return 0


def hello_pid(session: Session) -> int:
    for pid in processes_in_namespace(session.namespaces.get("pid")):
        try:
            if b"bingux-shell-hello" in Path(f"/proc/{pid}/cmdline").read_bytes():
                return pid
        except OSError:
            continue
    raise SystemExit("the hello plugin is not running in the session")


def summarise(values: list[float]) -> dict:
    if not values:
        return {"n": 0}
    return {"n": len(values), "median": statistics.median(values), "max": max(values)}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--renderer", default="software", choices=("software", "gles", "vulkan"))
    parser.add_argument("--scale", type=int, default=1, choices=(1, 2))
    parser.add_argument("--rounds", type=int, default=10)
    parser.add_argument("--out", type=Path)
    args = parser.parse_args()

    stack = Stack.discover(desktop="plugins")
    hello = stack.shell_binary("bingux-shell-hello")
    if hello is None:
        raise SystemExit("bingux-shell-hello is not built (set BINGUX_SHELL_TARGET)")
    config = SessionConfig(
        renderer=args.renderer,
        plugins=(
            Block("safe-areas", switch=True),
            program_plugin("hello", hello, popup_width=400, popup_height=600, probe=True),
        ),
    )
    artefacts = Path(tempfile.mkdtemp(prefix="shell-measure-"))
    result: dict = {"renderer": args.renderer, "scale": args.scale, "rounds": args.rounds, "artefacts": str(artefacts)}
    with Session(stack, artefacts, name="measure", desktop="plugins", config=config, services=()) as desktop:
        if args.scale != 1:
            output = desktop._objects("output")[0]["id"]
            desktop.gnoblinctl("output", "call", str(output), "apply", f"scale={args.scale}")
            time.sleep(1.0)
            desktop.size = desktop._layout()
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
        log = desktop.gnoblinctl("log", "--plugin", "hello", "--limit", "5000", check=False)
        if "hello-probe" not in log:
            log = desktop.tail("gnoblin.log", 5000)
        desktop.screenshot("measure-final")
        result["log_lines"] = log.count("hello-probe")
    writes: dict[str, list[tuple[str, float]]] = {}
    sizes: dict[str, str] = {}
    for line in log.splitlines():
        if match := WRITE.search(line):
            label, w, h, _, render = match.groups()
            sizes[label] = f"{w}x{h}"
            writes.setdefault(f"{label}:render_us", []).append(("", float(render)))
        elif match := SHOWN.search(line):
            label, after, drew = match.groups()
            writes.setdefault(f"{label}:after_write_us", []).append(("", float(after)))
            if drew != "NaN":
                writes.setdefault(f"{label}:compositor_draw_ms", []).append(("", float(drew)))
    result["pictures"] = sizes
    result["timings"] = {key: summarise([value for _, value in values]) for key, values in sorted(writes.items())}
    text = json.dumps(result, indent=2)
    print(text)
    if args.out:
        args.out.write_text(text + "\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
