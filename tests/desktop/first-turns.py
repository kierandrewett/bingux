#!/usr/bin/env python3
"""What the first root of each surface costs the plugin thread, with the plugins loaded together in one Gnoblin session.

    GNOBLIN_PREFIX=PREFIX BINGUX_SHELL_TARGET=DIR tests/desktop/first-turns.py [--renderer software|gles] [--scale N] [--mode WxH]
        [--repeat N] [--out FILE.json]

Each surface is triggered once in a session that has been idle for a few seconds: the OSD's first card, a toast, the switcher's
strip, the window menu, the first-login card and the display labels. The host's turn lines (`BINGUX_SHELL_TIMING=1`) since the
trigger are printed with the CPU time of each turn (what the 5 ms budget is judged on: a loaded machine inflates wall time, not
the CPU time of a turn by much), the wall time, the build and apply parts of the shell's pump, and the components that spent the
most in render (`components=Name:ms:count`). `--repeat N` runs the whole session N times, one after the other, so a result is a
sample of N and the table shows the median and the worst of the first turn of each surface.

The gate (design/shell.md, "Native plugins"): a surface's first turn costs under 5 ms of CPU time with the machine idle (software
renderer, 1080p, scale 1). Run it on an idle machine; the output starts with the load average and says so.
"""

from __future__ import annotations

import argparse
import json
import os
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

PLUGINS = {
    "osd": "bingux-shell-osd",
    "bingux-notifications": "bingux-shell-notifications",
    "switcher": "bingux-shell-switcher",
    "window-tools": "bingux-shell-window-tools",
}
TURN = re.compile(r"shell-turn (.*)|shell: slow (?:turn|write) \([^)]*\): (.*)")
NUMBER = re.compile(r"(\w+)=(\d+)")
COMPONENTS = re.compile(r"components=(\S+)")
NOTIFICATIONS = "org.freedesktop.Notifications"
# A turn under this much CPU time is not worth a line.
SHOWN_US = 400

COLOUR_LOOP = r"""#!/bin/sh
name=$1
printf '\033[?25l'
while :; do
    printf '\033[48;2;%sm\033[2J\033[H' "$(cat /tmp/colour-$name)"
    sleep 1
done
"""


def notify(session: Session, summary: str, body: str) -> None:
    session.run(
        ["gdbus", "call", "--session", "--dest", NOTIFICATIONS, "--object-path", "/org/freedesktop/Notifications", "--method",
         f"{NOTIFICATIONS}.Notify", "--", "measure", "0", "", summary, body, "@as []", "{'urgency': <byte 1>}", "0"],
        check=False,
    )  # fmt: skip


def turns_since(session: Session, before: int) -> list[dict]:
    text = session.gnoblinctl("log", "--limit", "1000000", check=False, timeout=120)
    rows = []
    for line in text.splitlines()[before:]:
        match = TURN.search(line)
        if not match:
            continue
        row: dict = {key: int(value) for key, value in NUMBER.findall(match.group(1) or match.group(2))}
        named = re.search(r'plugin="([\w-]+)"', line)
        row["plugin"] = named.group(1) if named else "?"
        # What the budget counts: the thread's CPU time, picture writes apart.
        row["turn_us"] = row.get("cpu_us", 0) - row.get("write_cpu_us", 0)
        found = COMPONENTS.search(line)
        row["components"] = found.group(1) if found else ""
        rows.append(row)
    return rows


def log_length(session: Session) -> int:
    return len(session.gnoblinctl("log", "--limit", "1000000", check=False, timeout=120).splitlines())


def one_session(args, stack: Stack, scratch: Path) -> dict[str, list[dict]]:
    plugins = []
    for name, crate in PLUGINS.items():
        library = stack.shell_plugin(crate)
        if library is None:
            raise SystemExit(f"{crate} is not built (set BINGUX_SHELL_TARGET)")
        plugins.append(native_plugin(name, library))
    config = SessionConfig(
        renderer=args.renderer,
        plugins=(
            Block("window-switcher", switch=False),
            Block("window-menu", switch=False),
            Block("alerts", switch=False),
            *plugins,
        ),
    )
    env = {"BINGUX_SHELL_TIMING": "1", "BINGUX_REDUCED_MOTION": "0"}
    if "BINGUX_TRACE" in os.environ:
        env["BINGUX_TRACE"] = os.environ["BINGUX_TRACE"]
    found: dict[str, list[dict]] = {}
    with Session(stack, scratch, name="first-turns", desktop="plugins", config=config, services=(), env=env) as desktop:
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
        call = lambda *a: desktop.gnoblinctl("plugin", "call", *a, check=False)  # noqa: E731
        time.sleep(args.idle)

        def phase(name: str, action, seconds: float = 1.5) -> None:
            before = log_length(desktop)
            action()
            time.sleep(seconds)
            found[name] = turns_since(desktop, before)

        phase("osd first card", lambda: call("osd::show", "audio-volume-high", "Volume", "40", "100"))
        phase("osd second card", lambda: call("osd::show", "audio-volume-high", "Volume", "70", "100"))
        phase(
            "toast first",
            lambda: notify(
                desktop, "Message", "A body that is long enough to wrap onto a second line in the card, " * 2
            ),
        )
        phase(
            "toast second",
            lambda: notify(desktop, "Message 2", "Another body that wraps onto a second line in the card, " * 2),
        )
        time.sleep(7.0)  # the toasts go
        for name, rgb in (("red", "230;30;30"), ("green", "30;200;60"), ("blue", "40;70;235")):
            (desktop.root / "tmp" / f"colour-{name}").write_text(rgb)
            desktop.launch(
                ["foot", "-T", name, "-a", name, "-W", "50x14", "sh", "/tmp/bin/colour-loop", name], title=name
            )
            time.sleep(0.7)
        time.sleep(1.0)

        def switch() -> None:
            desktop.key_down("Alt_L")
            desktop.key_tap("Tab", settle=0.35)
            desktop.key_up("Alt_L", settle=0.4)

        phase("switcher first strip", switch)
        phase("window menu first", lambda: desktop.key("Alt_L", "space"))
        desktop.key("Escape")
        time.sleep(0.8)
        phase("window menu second", lambda: desktop.key("Alt_L", "space"))
        desktop.key("Escape")
        time.sleep(0.8)
        phase(
            "display labels",
            lambda: call(
                "window-tools::identify", json.dumps([desktop._objects("output")[0].get("name", "Virtual-1")])
            ),
        )
        call("window-tools::identify-hide")
        phase("first-login card", lambda: call("window-tools::intro", "show"))
        call("window-tools::intro", "dismiss")
    return found


def report(runs: list[dict[str, list[dict]]]) -> dict:
    summary: dict = {}
    print(
        f"{'surface':<24} {'first turn, cpu ms without writes (median / worst)':<38} turns over {SHOWN_US / 1000} ms: cpu ms"
    )
    for name in runs[0]:
        firsts = []
        for run in runs:
            rows = [row for row in run.get(name, []) if row.get("turn_us", 0) >= SHOWN_US]
            firsts.append(rows)
        costs = [rows[0]["turn_us"] / 1000 for rows in firsts if rows]
        worst_turns = [max(row["turn_us"] for row in rows) / 1000 for rows in firsts if rows]
        if not costs:
            print(f"{name:<24} no turn over {SHOWN_US / 1000} ms")
            summary[name] = {}
            continue
        sample = max(firsts, key=lambda rows: rows[0]["turn_us"] if rows else 0)
        spread = " ".join(f"{row['turn_us'] / 1000:.1f}" for row in sample[:6])
        print(
            f"{name:<24} {statistics.median(costs):6.1f} / {max(costs):6.1f}"
            f"   (longest turn of any: {statistics.median(worst_turns):.1f} / {max(worst_turns):.1f})   worst run: {spread}"
        )
        for row in sample[:3]:
            parts = {
                key: row.get(key, 0) / 1000
                for key in (
                    "total_us",
                    "render_us",
                    "tick_us",
                    "build_us",
                    "apply_us",
                    "fonts_us",
                    "measure_us",
                    "write_us",
                    "stage_us",
                    "other_us",
                )
            }
            print(
                "    "
                + " ".join(f"{key[:-3]}={value:.1f}" for key, value in parts.items())
                + f" turn_cpu={row['turn_us'] / 1000:.1f} {row['plugin']} {row['components']}"
            )
        summary[name] = {"first_cpu_ms": costs, "worst_cpu_ms": worst_turns, "worst_run": sample[:6]}
    return summary


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--renderer", default="software", choices=("software", "gles", "vulkan"))
    parser.add_argument("--scale", type=float, default=1.0)
    parser.add_argument("--mode", help="the output's mode, WxH, before the scale is applied")
    parser.add_argument("--repeat", type=int, default=1)
    parser.add_argument(
        "--idle", type=float, default=4.0, help="seconds the session is left alone before the first surface"
    )
    parser.add_argument("--out", type=Path)
    args = parser.parse_args()
    load = subprocess.run(["uptime"], capture_output=True, text=True, check=False).stdout.strip()
    print(f"machine: {load}")
    stack = Stack.discover(desktop="plugins")
    runs = []
    for index in range(args.repeat):
        scratch = Path(tempfile.mkdtemp(prefix="first-turns-"))
        runs.append(one_session(args, stack, scratch))
        print(
            f"run {index + 1}/{args.repeat} done, load: {subprocess.run(['uptime'], capture_output=True, text=True, check=False).stdout.strip()}"
        )
    summary = report(runs)
    if args.out:
        args.out.write_text(
            json.dumps(
                {"machine": load, "renderer": args.renderer, "scale": args.scale, "runs": runs, "summary": summary},
                indent=2,
            )
            + "\n"
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
