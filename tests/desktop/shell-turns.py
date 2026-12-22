#!/usr/bin/env python3
"""What each Bingux shell plugin costs the plugin thread, with every surface loaded in one Gnoblin session.

    GNOBLIN_PREFIX=PREFIX BINGUX_SHELL_TARGET=shell/target tests/desktop/shell-turns.py \\
        [--renderer software|gles] [--scale 1|2] [--mode WxH] [--out FILE.json]

Every native plugin runs on Gnoblin's one plugin thread (design/shell.md, "Where painting runs"), so what matters is the time the
thread is busy in each turn of each plugin, and in all of them together. The shell host times each turn (`bingux_shell_host::timing`)
and, with `BINGUX_SHELL_TIMING=1`, logs a `shell-turn` line for every turn that painted and a `shell-first-paint` line for the first
picture of each node. This script starts the wallpaper, the OSD, the notifications, the switcher and the window tools together, runs
each surface through a scenario in phases, and reports for each phase and plugin: the turns, the thread's CPU time per turn (median,
90th percentile, worst), the wall time per turn, the share of it spent in `render` (layout, paint, comparison) and in the picture write
(`set_pixels`), the pixels written, and the share of the phase the plugin thread was busy.

The CPU time is what the budget is judged on: a loaded machine inflates every wall-clock number.
"""

from __future__ import annotations

import argparse
import json
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import numpy as np  # noqa: E402
from bxdesktop import Session, Stack  # noqa: E402
from bxdesktop.kdl import Block, SessionConfig, native_plugin  # noqa: E402
from PIL import Image  # noqa: E402

PLUGINS = {
    "wallpaper": "bingux-shell-wallpaper",
    "osd": "bingux-shell-osd",
    "bingux-notifications": "bingux-shell-notifications",
    "switcher": "bingux-shell-switcher",
    "window-tools": "bingux-shell-window-tools",
}
TURN = re.compile(r"shell-turn (.*)")
FIRST = re.compile(r"shell-first-paint (.*)")
SLOW = re.compile(r"shell: slow turn \([^)]*\): (.*)")
NUMBER = re.compile(r"(\w+)=(\d+)")

COLOUR_LOOP = r"""#!/bin/sh
name=$1
printf '\033[?25l'
while :; do
    printf '\033[48;2;%sm\033[2J\033[H' "$(cat /tmp/colour-$name)"
    sleep 1
done
"""
NOTIFICATIONS = "org.freedesktop.Notifications"


def picture(path: Path, width: int, height: int, seed: int) -> None:
    x = np.linspace(0, 255, width, dtype=np.float32)[None, :].repeat(height, 0)
    y = np.linspace(0, 255, height, dtype=np.float32)[:, None].repeat(width, 1)
    rng = np.random.default_rng(seed)
    noise = rng.integers(0, 40, size=(height, width), dtype=np.uint8)
    pixels = np.stack([x, y, np.full_like(x, (seed * 85) % 256)], axis=-1).astype(np.uint8)
    pixels[..., 0] = np.clip(pixels[..., 0].astype(np.int16) + noise, 0, 255).astype(np.uint8)
    path.parent.mkdir(parents=True, exist_ok=True)
    Image.fromarray(pixels).save(path)


def percentile(values: list[float], share: float) -> float:
    ordered = sorted(values)
    return ordered[min(len(ordered) - 1, int(share * len(ordered)))]


def summarise(rows: list[dict[str, int]], seconds: float) -> dict:
    if not rows:
        return {"turns": 0}
    cpu = [row["cpu_us"] for row in rows]
    wall = [row["total_us"] for row in rows]
    return {
        "turns": len(rows),
        "cpu_us": {"p50": statistics.median(cpu), "p90": percentile(cpu, 0.9), "max": max(cpu)},
        "wall_us": {"p50": statistics.median(wall), "p90": percentile(wall, 0.9), "max": max(wall)},
        "render_us_p50": statistics.median(row["render_us"] for row in rows),
        "layout_us_p50": statistics.median(row["layout_us"] for row in rows),
        "paint_us_p50": statistics.median(row["paint_us"] for row in rows),
        "compare_us_p50": statistics.median(row["compare_us"] for row in rows),
        "stage_us": {
            "p50": statistics.median(row.get("stage_us", 0) for row in rows),
            "max": max(row.get("stage_us", 0) for row in rows),
        },
        "stage_calls_p50": statistics.median(row.get("stage_calls", 0) for row in rows),
        "write_us": {
            "p50": statistics.median(row["write_us"] for row in rows),
            "p90": percentile([row["write_us"] for row in rows], 0.9),
            "max": max(row["write_us"] for row in rows),
        },
        "pixels_per_turn_p50": statistics.median(row["pixels"] for row in rows),
        "pixels_max": max(row["pixels"] for row in rows),
        "busy_share": round(sum(cpu) / 1e6 / max(seconds, 0.001), 4),
    }


class Run:
    """One session, and the log lines each phase added."""

    def __init__(self, session: Session):
        self.session = session
        self.seen = 0
        self.phases: dict[str, dict] = {}
        self.first: list[dict] = []
        self.slow: list[str] = []

    def lines(self) -> list[str]:
        text = self.session.gnoblinctl("log", "--limit", "1000000", check=False, timeout=120)
        return text.splitlines()

    def phase(self, name: str, seconds: float, action) -> None:
        # The first call of a phase runs `action`, then lets `seconds` pass; the lines since the last phase are its.
        before = self.lines()
        started = time.monotonic()
        action()
        remaining = seconds - (time.monotonic() - started)
        if remaining > 0:
            time.sleep(remaining)
        spent = time.monotonic() - started
        lines = self.lines()
        added = lines[len(before) :] if len(lines) >= len(before) else lines
        per: dict[str, list[dict[str, int]]] = {}
        for line in added:
            plugin = next((p for p in PLUGINS if f'"{p}"' in line or f"[{p}]" in line or f" {p} " in line), "?")
            if match := (TURN.search(line) or SLOW.search(line)):
                per.setdefault(plugin, []).append({k: int(v) for k, v in NUMBER.findall(match.group(1))})
            elif match := FIRST.search(line):
                self.first.append(
                    {"phase": name, "plugin": plugin, **{k: int(v) for k, v in NUMBER.findall(match.group(1))}}
                )
            if SLOW.search(line):
                self.slow.append(f"{name}: {plugin}: {line.strip().split('slow turn', 1)[1][:900]}")
        every = [row for rows in per.values() for row in rows]
        self.phases[name] = {
            "seconds": round(spent, 2),
            "all_plugins": summarise(every, spent),
            "per_plugin": {plugin: summarise(rows, spent) for plugin, rows in sorted(per.items())},
        }


def notify(session: Session, summary: str, body: str) -> None:
    session.run(
        ["gdbus", "call", "--session", "--dest", NOTIFICATIONS, "--object-path", "/org/freedesktop/Notifications", "--method",
         f"{NOTIFICATIONS}.Notify", "--", "measure", "0", "", summary, body, "@as []", "{'urgency': <byte 1>}", "0"],
        check=False,
    )  # fmt: skip


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--renderer", default="software", choices=("software", "gles", "vulkan"))
    parser.add_argument("--scale", type=float, default=1.0)
    parser.add_argument("--mode", help="the output's mode, WxH, before the scale is applied")
    parser.add_argument("--out", type=Path)
    args = parser.parse_args()

    stack = Stack.discover(desktop="plugins")
    plugins = []
    for name, crate in PLUGINS.items():
        library = stack.shell_plugin(crate)
        if library is None:
            raise SystemExit(f"{crate} is not built (set BINGUX_SHELL_TARGET)")
        plugins.append(native_plugin(name, library))
    emitter = stack.shell_plugin("bingux-test-panel-emitter")
    config = SessionConfig(
        renderer=args.renderer,
        plugins=(
            Block("window-switcher", switch=False),
            Block("window-menu", switch=False),
            Block("alerts", switch=False),
            *plugins,
            *([native_plugin("panel-emitter", emitter)] if emitter else ()),
        ),
    )
    artefacts = Path(tempfile.mkdtemp(prefix="shell-turns-"))
    scratch = artefacts / "pictures"
    width, height = (int(n) for n in args.mode.split("x")) if args.mode else (1920, 1080)
    # A picture as big as the output's pixels, so the wallpaper's decode and cover are the real work.
    picture(scratch / "a.png", width * round(args.scale), height * round(args.scale), 1)
    picture(scratch / "b.png", width * round(args.scale), height * round(args.scale), 2)
    files = {f"Pictures/{name}": (scratch / name).read_bytes() for name in ("a.png", "b.png")}
    result: dict = {
        "renderer": args.renderer,
        "scale": args.scale,
        "mode": args.mode or "default",
        "artefacts": str(artefacts),
        "uptime": subprocess.run(["uptime"], capture_output=True, text=True, check=False).stdout.strip(),
    }
    env = {"BINGUX_SHELL_TIMING": "1", "BINGUX_REDUCED_MOTION": "0"}
    with Session(
        stack, artefacts, name="turns", desktop="plugins", config=config, services=(), env=env, home_files=files
    ) as desktop:
        run = Run(desktop)
        loop = desktop.root / "tmp" / "bin" / "colour-loop"
        loop.parent.mkdir(parents=True, exist_ok=True)
        loop.write_text(COLOUR_LOOP)
        loop.chmod(0o755)
        desktop.wait_until(
            lambda: all(
                next((row for row in desktop._gnoblin_json("plugin", "list") if row["name"] == p), {}).get("state")
                == "running"
                for p in PLUGINS
            ),
            60,
            "every plugin to run",
        )
        output = desktop._objects("output")[0]["id"]
        settings = [f"scale={args.scale}"] + ([f"mode={args.mode}@60.000"] if args.mode else [])
        if args.scale != 1.0 or args.mode:
            desktop.gnoblinctl("output", "call", str(output), "apply", *settings)
            time.sleep(2.0)
            desktop.relayout()
        result["output_logical"] = list(desktop.size[2:])

        def set_picture(name: str) -> None:
            target = desktop.root / "home" / ".config" / "bingux" / "bingux.toml"
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(f'[desktop]\nwallpaper = "{desktop.home}/Pictures/{name}"\n')

        run.phase("start", 3.0, lambda: None)
        run.phase("idle", 6.0, lambda: None)
        run.phase("wallpaper-first-picture", 8.0, lambda: set_picture("a.png"))
        run.phase("wallpaper-cross-fade", 8.0, lambda: set_picture("b.png"))
        call = lambda *a: desktop.gnoblinctl("plugin", "call", *a, check=False)  # noqa: E731

        def osd() -> None:
            for level in (10, 40, 70, 100, 60, 30):
                call("osd::show", "audio-volume-high", "Volume", str(level), "100")
                time.sleep(0.25)

        run.phase("osd", 4.0, osd)

        def notifications() -> None:
            for index in range(4):
                notify(
                    desktop,
                    f"Message {index}",
                    "A body that is long enough to wrap onto a second line in the card, " * 2,
                )
                time.sleep(0.4)
            time.sleep(1.5)
            call("notifications::history", "open")
            time.sleep(1.5)
            call("notifications::history", "close")

        run.phase("notifications", 7.0, notifications)

        windows = []

        def open_windows() -> None:
            for name, rgb in (("red", "230;30;30"), ("green", "30;200;60"), ("blue", "40;70;235")):
                (desktop.root / "tmp" / f"colour-{name}").write_text(rgb)
                windows.append(
                    desktop.launch(
                        ["foot", "-T", name, "-a", name, "-W", "50x14", "sh", "/tmp/bin/colour-loop", name], title=name
                    )
                )
                time.sleep(0.7)

        run.phase("windows-open", 3.0, open_windows)

        def switch() -> None:
            desktop.key_down("Alt_L")
            for _ in range(4):
                desktop.key_tap("Tab", settle=0.35)
            desktop.key_up("Alt_L", settle=0.4)

        run.phase("switcher", 4.0, switch)

        def tools() -> None:
            desktop.key("Alt_L", "space")
            time.sleep(0.8)
            desktop.key("Escape")
            call("window-tools::identify", json.dumps([desktop._objects("output")[0].get("name", "Virtual-1")]))
            time.sleep(1.0)
            call("window-tools::identify-hide")
            call("window-tools::intro", "show")
            time.sleep(1.0)
            call("window-tools::intro", "dismiss")

        run.phase("window-tools", 5.0, tools)

        def everything() -> None:
            for round_ in range(6):
                call("osd::show", "audio-volume-high", "Volume", str(10 + round_ * 15), "100")
                notify(desktop, f"Burst {round_}", "x" * 80)
                desktop.key_down("Alt_L")
                desktop.key_tap("Tab", settle=0.1)
                desktop.key_up("Alt_L", settle=0.1)
                time.sleep(0.4)

        run.phase("all-together", 6.0, everything)
        desktop.screenshot("turns-final")
        result["phases"] = run.phases
        result["first_paints"] = sorted(run.first, key=lambda row: -row["render_us"])
        result["slow_turns"] = run.slow
    text = json.dumps(result, indent=2)
    print(text)
    if args.out:
        args.out.write_text(text + "\n")
    shutil.rmtree(scratch, ignore_errors=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
