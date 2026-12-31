#!/usr/bin/env python3
"""What the Bingux shell plugins cost when nothing happens: threads, wakeups and memory of an idle headless session.

    GNOBLIN_PREFIX=PREFIX BINGUX_SHELL_TARGET=shell/target tests/desktop/shell-idle.py \\
        [--renderer software|gles] [--seconds 60] [--label NAME] [--out FILE.json]

The script starts a headless Gnoblin session whose plugins are every shell plugin (the 13 libraries of `shell/plugins` but `hello`),
waits until each runs, lets the session settle, and then reads `/proc` of every Gnoblin process in the session twice, `--seconds`
apart. For each process it reports:

* the number of threads, and the threads by name (a name is what `/proc/PID/task/TID/comm` says: the first 15 bytes);
* for each thread name, the CPU time (`utime + stime`, as a percentage of one core) and the context switches per second
  (voluntary and non-voluntary), which is how often the thread woke up. The counts do not depend on how loaded the machine is;
* the memory of the process: Rss, Anonymous, Private_Dirty and Pss from `smaps_rollup`, and `RssShmem` from `status`.

Nothing in the session is touched while it is sampled. The session pins the colour scheme, accent and motion by the environment's
`BINGUX_*` variables the way every session test does, and sets `BINGUX_SHELL_TIMING=0`, so the shell's watchdog thread and turn log
are off: they are what a test asks for, not what a person's desktop runs.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import sys
import tempfile
import time
from collections import defaultdict
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from bxdesktop import Session, Stack  # noqa: E402
from bxdesktop.kdl import Block, SessionConfig, native_plugin  # noqa: E402
from bxdesktop.session import processes_in_namespace  # noqa: E402

TICKS = os.sysconf("SC_CLK_TCK")

# The plugin name of the session's config and the crate of its library, as the preview's config names them.
PLUGINS = (
    ("wallpaper", "bingux-shell-wallpaper"),
    ("bingux-notifications", "bingux-shell-notifications"),
    ("osd", "bingux-shell-osd"),
    ("switcher", "bingux-shell-switcher"),
    ("window-tools", "bingux-shell-window-tools"),
    ("control-centre", "bingux-shell-control-centre"),
    ("bingux-window-frames", "bingux-shell-window-frames"),
    ("top-bar", "bingux-shell-top-bar"),
    ("search", "bingux-shell-search"),
    ("sidebar", "bingux-shell-sidebar"),
    ("dock", "bingux-shell-dock"),
    ("emoji", "bingux-shell-emoji"),
    ("bingux-capture", "bingux-shell-capture"),
)
USER_FILES = {".config/bingux/bingux.toml": "[desktop]\n"}


def threads(pid: int) -> dict[int, tuple[str, int, int]]:
    """Each thread of `pid`: its name, its CPU ticks (user and system) and its context switches."""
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


def memory(pid: int) -> dict[str, int]:
    """Rss, Anonymous, Private_Dirty and Pss in MiB, and the shared memory the process holds (`RssShmem`)."""
    found: dict[str, int] = {}
    try:
        for line in Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines():
            key, _, rest = line.partition(":")
            if key in ("Rss", "Anonymous", "Private_Dirty", "Pss"):
                found[key] = int(rest.split()[0]) // 1024
        for line in Path(f"/proc/{pid}/status").read_text().splitlines():
            if line.startswith("RssShmem:"):
                found["Shmem"] = int(line.split()[1]) // 1024
    except OSError:
        pass
    return found


def command(pid: int) -> str:
    try:
        words = Path(f"/proc/{pid}/cmdline").read_bytes().split(b"\0")
    except OSError:
        return ""
    return " ".join(word.decode(errors="replace") for word in words[:6]).strip()


def gnoblin_processes(session: Session) -> dict[int, str]:
    found = {}
    for pid in processes_in_namespace(session.namespaces.get("pid")):
        words = command(pid).split()
        if words and Path(words[0]).name.startswith("gnoblin"):
            found[pid] = command(pid)
    return found


def measure(session: Session, seconds: float) -> list[dict]:
    pids = gnoblin_processes(session)
    before = {pid: threads(pid) for pid in pids}
    started = time.monotonic()
    time.sleep(seconds)
    after = {pid: threads(pid) for pid in pids}
    elapsed = time.monotonic() - started
    rows = []
    for pid, cmd in pids.items():
        by_name: dict[str, dict[str, float]] = defaultdict(lambda: {"threads": 0, "cpu_pct": 0.0, "wakeups_s": 0.0})
        for tid, (name, ticks, switches) in after[pid].items():
            first = before[pid].get(tid, (name, ticks, switches))
            entry = by_name[name]
            entry["threads"] += 1
            entry["cpu_pct"] += 100 * (ticks - first[1]) / TICKS / elapsed
            entry["wakeups_s"] += (switches - first[2]) / elapsed
        rows.append(
            {
                "pid": pid,
                "cmd": cmd,
                "threads": len(after[pid]),
                "cpu_pct": round(sum(e["cpu_pct"] for e in by_name.values()), 2),
                "wakeups_s": round(sum(e["wakeups_s"] for e in by_name.values()), 1),
                "memory_mib": memory(pid),
                "by_name": {
                    name: {key: round(value, 2) for key, value in entry.items()}
                    for name, entry in sorted(by_name.items(), key=lambda item: -item[1]["threads"])
                },
            }
        )
    rows.sort(key=lambda row: -row["threads"])
    return rows


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--renderer", default="software", choices=("software", "gles", "vulkan"))
    parser.add_argument("--seconds", type=float, default=60.0)
    parser.add_argument("--settle", type=float, default=10.0)
    parser.add_argument("--label", default="")
    parser.add_argument("--out", type=Path)
    args = parser.parse_args()

    stack = Stack.discover(desktop="plugins")
    plugins = []
    for name, crate in PLUGINS:
        library = stack.shell_plugin(crate)
        if library is None:
            raise SystemExit(f"{crate} is not built (set BINGUX_SHELL_TARGET)")
        plugins.append(native_plugin(name, library))
    config = SessionConfig(renderer=args.renderer, plugins=(Block("safe-areas", switch=True), *plugins))
    artefacts = Path(tempfile.mkdtemp(prefix="shell-idle-"))
    result: dict = {
        "label": args.label,
        "renderer": args.renderer,
        "seconds": args.seconds,
        "loadavg": open("/proc/loadavg").read().split()[:3],
    }
    with Session(
        stack,
        artefacts,
        name="idle",
        desktop="plugins",
        config=config,
        services=(),
        env={"BINGUX_SHELL_TIMING": "0", "BINGUX_REDUCED_MOTION": "0"},
        home_files=USER_FILES,
    ) as desktop:
        names = [name for name, _ in PLUGINS]
        desktop.wait_until(
            lambda: all(
                next((row for row in desktop._gnoblin_json("plugin", "list") if row["name"] == n), {}).get("state")
                == "running"
                for n in names
            ),
            120,
            "the plugins to run",
        )
        time.sleep(args.settle)
        result["processes"] = measure(desktop, args.seconds)
    result["artefacts"] = str(artefacts)
    text = json.dumps(result, indent=1)
    if args.out:
        args.out.write_text(text + "\n")
    for row in result["processes"]:
        print(
            f"{row['cmd'][:70]}: threads={row['threads']} cpu={row['cpu_pct']}% wakeups/s={row['wakeups_s']} "
            f"mem={row['memory_mib']}"
        )
        for name, entry in list(row["by_name"].items())[:40]:
            print(f"    {name:<18} x{entry['threads']:<3.0f} cpu={entry['cpu_pct']:<5} wake/s={entry['wakeups_s']}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
