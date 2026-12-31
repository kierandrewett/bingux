#!/usr/bin/env python3
"""What one Bingux program costs when nothing happens: its threads, wakeups and CPU over a stretch of idle time.

    tests/desktop/program-idle.py [--seconds 60] [--stubs] [--label NAME] [--out FILE.json] -- PROGRAM [ARGUMENT...]

The program runs with a runtime directory of its own and is sampled twice from `/proc/PID/task`, `--seconds` apart, after
`--settle` seconds. The counts (context switches per second for each thread name, the number of threads) do not depend on how
loaded the machine is. With `--stubs` the program finds `pactl` and `gnoblinctl` on its path that answer a snapshot with an empty
one and then wait for ever, which is a sound server and a compositor with nothing to report: what `bingux-statusd` sees on a
desktop with no sound playing.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import signal
import subprocess
import sys
import tempfile
import time
from collections import defaultdict
from pathlib import Path

TICKS = os.sysconf("SC_CLK_TCK")

PACTL = """#!/bin/sh
# A sound server with one sink, one source and nothing playing; `subscribe` says nothing for ever.
case "$*" in
*subscribe*) exec sleep 100000 ;;
*"list sinks"*) echo '[{"name":"sink","description":"Sink","mute":false,"volume":{"front-left":{"value":32768}}}]' ;;
*"list sources"*) echo '[{"index":1,"name":"source","description":"Source","mute":false,"volume":{"front-left":{"value":32768}}}]' ;;
*"list source-outputs"*) echo '[]' ;;
*info*) echo '{"default_sink_name":"sink","default_source_name":"source"}' ;;
*) echo '[]' ;;
esac
"""
GNOBLINCTL = """#!/bin/sh
exec sleep 100000
"""


def threads(pid: int) -> dict[int, tuple[str, int, int]]:
    found = {}
    for task in Path(f"/proc/{pid}/task").iterdir():
        try:
            stat = (task / "stat").read_text()
            status = (task / "status").read_text()
        except OSError:
            continue
        name = stat[stat.index("(") + 1 : stat.rindex(")")]
        fields = stat[stat.rindex(")") + 2 :].split()
        ticks = int(fields[11]) + int(fields[12])
        switches = sum(int(m.group(1)) for m in re.finditer(r"ctxt_switches:\s+(\d+)", status))
        found[int(task.name)] = (name, ticks, switches)
    return found


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--seconds", type=float, default=60.0)
    parser.add_argument("--settle", type=float, default=8.0)
    parser.add_argument("--stubs", action="store_true")
    parser.add_argument("--label", default="")
    parser.add_argument("--out", type=Path)
    parser.add_argument("command", nargs="+")
    args = parser.parse_args()
    command = args.command[1:] if args.command[0] == "--" else args.command

    with tempfile.TemporaryDirectory(prefix="program-idle-") as directory:
        root = Path(directory)
        runtime = root / "run"
        runtime.mkdir()
        env = {**os.environ, "XDG_RUNTIME_DIR": str(runtime), "XDG_DATA_HOME": str(root / "data")}
        if args.stubs:
            stubs = root / "bin"
            stubs.mkdir()
            for name, text in (("pactl", PACTL), ("gnoblinctl", GNOBLINCTL)):
                (stubs / name).write_text(text)
                (stubs / name).chmod(0o755)
            env["PATH"] = f"{stubs}:{env['PATH']}"
        child = subprocess.Popen(command, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
        try:
            time.sleep(args.settle)
            if child.poll() is not None:
                print(child.stderr.read().decode(errors="replace"), file=sys.stderr)
                raise SystemExit(f"{command[0]} ended with {child.returncode}")
            before = threads(child.pid)
            began = time.monotonic()
            time.sleep(args.seconds)
            after = threads(child.pid)
            elapsed = time.monotonic() - began
        finally:
            child.send_signal(signal.SIGTERM)
            try:
                child.wait(timeout=10)
            except subprocess.TimeoutExpired:
                child.kill()
    by_name: dict[str, dict[str, float]] = defaultdict(lambda: {"threads": 0, "cpu_pct": 0.0, "wakeups_s": 0.0})
    for tid, (name, ticks, switches) in after.items():
        first = before.get(tid, (name, ticks, switches))
        entry = by_name[name]
        entry["threads"] += 1
        entry["cpu_pct"] += 100 * (ticks - first[1]) / TICKS / elapsed
        entry["wakeups_s"] += (switches - first[2]) / elapsed
    result = {
        "label": args.label,
        "command": command,
        "seconds": round(elapsed, 1),
        "threads": len(after),
        "cpu_pct": round(sum(e["cpu_pct"] for e in by_name.values()), 2),
        "wakeups_s": round(sum(e["wakeups_s"] for e in by_name.values()), 2),
        "by_name": {name: {k: round(v, 2) for k, v in entry.items()} for name, entry in sorted(by_name.items())},
    }
    text = json.dumps(result, indent=1)
    if args.out:
        args.out.write_text(text + "\n")
    print(text)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
