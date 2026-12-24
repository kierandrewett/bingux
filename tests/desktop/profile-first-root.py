#!/usr/bin/env python3
"""Where the time of a first root goes: the system calls the plugin thread makes while a plugin builds its first card.

    GNOBLIN_PREFIX=PREFIX BINGUX_SHELL_TARGET=DIR tests/desktop/profile-first-root.py osd|window-tools|notifications [--out FILE]

It starts a headless session with one plugin, attaches `strace -f -ttt -T` to the compositor, asks the plugin for its first card
(`osd::show`, `window-tools::intro show`, a notification), and prints the calls of the plugin thread that took longest and the files
it opened, in order, with the time between the first and the last of them. A turn whose wall time is much longer than its CPU time is
waiting for something: this says what. Needs `strace` and ptrace permission on the compositor.
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from bxdesktop import Session, Stack  # noqa: E402
from bxdesktop import procguard  # noqa: E402
from bxdesktop.kdl import SessionConfig, native_plugin  # noqa: E402
from bxdesktop.session import processes_in_namespace  # noqa: E402

PLUGINS = {
    "osd": ("osd", "bingux-shell-osd"),
    "window-tools": ("window-tools", "bingux-shell-window-tools"),
    "notifications": ("bingux-notifications", "bingux-shell-notifications"),
}
START = re.compile(r"^(\d+)\s+(\d+\.\d+)\s+(\w+)\((.*?)(?:\)\s+=\s+(-?\d+|\?)\b.*<(\d+\.\d+)>|\s*<unfinished \.\.\.>)$")
RESUME = re.compile(r"^(\d+)\s+(\d+\.\d+)\s+<\.\.\. (\w+) resumed>.*<(\d+\.\d+)>$")


def compositor_pid(session: Session) -> int:
    best = (0, 0)
    for pid in processes_in_namespace(session.namespaces.get("pid")):
        try:
            words = Path(f"/proc/{pid}/cmdline").read_bytes().split(b"\0")
            size = int(
                next(
                    line for line in Path(f"/proc/{pid}/status").read_text().splitlines() if line.startswith("VmRSS")
                ).split()[1]
            )
        except (OSError, StopIteration):
            continue
        if words and b"gnoblin" in words[0]:
            best = max(best, (size, pid))
    return best[1]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("plugin", choices=sorted(PLUGINS))
    parser.add_argument("--out", type=Path)
    args = parser.parse_args()
    name, crate = PLUGINS[args.plugin]
    stack = Stack.discover(desktop="plugins")
    library = stack.shell_plugin(crate)
    if library is None:
        raise SystemExit(f"{crate} is not built (set BINGUX_SHELL_TARGET)")
    config = SessionConfig(renderer="software", plugins=(native_plugin(name, library),))
    artefacts = Path(tempfile.mkdtemp(prefix="profile-root-"))
    trace = artefacts / "strace.txt"
    with Session(
        stack,
        artefacts,
        name="profile",
        desktop="plugins",
        config=config,
        services=(),
        env={"BINGUX_SHELL_TIMING": "1"},
    ) as desktop:
        desktop.wait_until(
            lambda: (
                next((r for r in desktop._gnoblin_json("plugin", "list") if r["name"] == name), {}).get("state")
                == "running"
            ),
            60,
            "the plugin to run",
        )
        time.sleep(4.0)
        pid = compositor_pid(desktop)
        tracer = procguard.popen(
            ["strace", "-f", "-ttt", "-T", "-s", "0", "-o", str(trace)]
            + [arg for task in sorted(Path(f"/proc/{pid}/task").iterdir()) for arg in ("-p", task.name)],
            stderr=subprocess.DEVNULL,
        )
        time.sleep(1.0)
        mark = time.time()
        if args.plugin == "osd":
            desktop.gnoblinctl("plugin", "call", "osd::show", "audio-volume-high", "Volume", "40", "100", check=False)
        elif args.plugin == "window-tools":
            desktop.gnoblinctl("plugin", "call", "window-tools::intro", "show", check=False)
        else:
            desktop.run(
                ["gdbus", "call", "--session", "--dest", "org.freedesktop.Notifications", "--object-path",
                 "/org/freedesktop/Notifications", "--method", "org.freedesktop.Notifications.Notify", "--",
                 "profile", "0", "", "Hello", "A body", "@as []", "{'urgency': <byte 1>}", "0"],
                check=False,
            )  # fmt: skip
        time.sleep(3.0)
        procguard.terminate(tracer, grace=10.0)
        log = desktop.gnoblinctl("log", "--limit", "100000", check=False)
    turn = [line for line in log.splitlines() if "shell-turn" in line or "slow turn" in line or "first-paint" in line]
    print("turn lines:")
    for line in turn[:6]:
        print("  ", line[-420:])
    calls = []
    pending: dict[int, tuple[float, str, str]] = {}
    for text in trace.read_text(errors="replace").splitlines():
        if match := START.match(text):
            tid, at, name, argtext, _, took = match.groups()
            if took is None:
                pending[int(tid)] = (float(at), name, argtext[:90])
            else:
                calls.append((float(at), int(tid), name, argtext[:90], float(took)))
        elif match := RESUME.match(text):
            tid, _, name, took = match.groups()
            if int(tid) in pending:
                at, started, argtext = pending.pop(int(tid))
                calls.append((at, int(tid), started, argtext, float(took)))
    window = [call for call in calls if call[0] >= mark]
    threads: dict[int, int] = {}
    for _, tid, _, _, _ in window:
        threads[tid] = threads.get(tid, 0) + 1
    busiest = max(threads, key=threads.get) if threads else 0
    print(
        f"strace: {len(window)} calls after the request; threads by number of calls: {sorted(threads.items(), key=lambda i: -i[1])[:4]}"
    )
    for tid in sorted(threads, key=threads.get, reverse=True)[:1]:
        mine = [call for call in window if call[1] == tid and call[2] != "futex" or call[1] == tid and call[4] < 0.2]
        print(f"\nthread {tid}: the slowest calls")
        for call in sorted(mine, key=lambda c: -c[4])[:14]:
            print(f"  +{(call[0] - mark) * 1000:8.1f} ms  {call[4] * 1000:7.2f} ms  {call[2]}({call[3]})")
        opened = [c for c in mine if c[2] in ("openat", "open") and "ENOENT" not in c[3]]
        print(f"  files opened by this thread: {len(opened)}; first {opened[0][3] if opened else ''}")
        opened = [c for c in opened if "fontconfig" not in c[3] and "/etc/fonts" not in c[3]]
        print(f"  without fontconfig's own files: {len(opened)}")
        for call in opened[:60]:
            print(f"    +{(call[0] - mark) * 1000:8.1f} ms  {call[3]}")
    if args.out:
        args.out.write_text(trace.read_text(errors="replace"))
    return 0 if busiest else 1


if __name__ == "__main__":
    raise SystemExit(main())
