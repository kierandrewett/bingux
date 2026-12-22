#!/usr/bin/env python3
"""What the Bingux shell plugins cost in memory when they are libraries of the compositor's process.

    GNOBLIN_PREFIX=PREFIX BINGUX_SHELL_TARGET=shell/target tests/desktop/shell-memory.py \\
        [--renderer software|gles] [--scale 1|2] [--out FILE.json]

Plugins no longer have processes of their own, so a plugin's share is the growth of the compositor's process when it is added. The
script starts a headless Gnoblin session once for each of these sets (each adds one plugin to the one before): none, the
wallpaper, the OSD, the notifications, the switcher, the window tools. For each it reads `/proc/PID/smaps_rollup` of every process of
the session once the plugins are idle, and again after each surface has been used once (a card shown, a menu opened), which is when
a plugin has made its text engine and its popups' roots.

Numbers are in KiB. `Pss` is a process's share of its pages with the processes that map them, so the Pss of all processes adds up to
what the session uses; `Rss` counts a shared library's pages in every process that maps it.
"""

from __future__ import annotations

import argparse
import json
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from bxdesktop import Session, Stack  # noqa: E402
from bxdesktop.kdl import Block, SessionConfig, native_plugin  # noqa: E402
from bxdesktop.session import processes_in_namespace  # noqa: E402

ORDER = [
    ("wallpaper", "bingux-shell-wallpaper"),
    ("osd", "bingux-shell-osd"),
    ("bingux-notifications", "bingux-shell-notifications"),
    ("switcher", "bingux-shell-switcher"),
    ("window-tools", "bingux-shell-window-tools"),
]
FIELDS = ("Rss", "Pss", "Pss_Anon", "Pss_File")


def rollup(pid: int) -> dict[str, int]:
    values = {}
    try:
        for line in Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines():
            key, _, rest = line.partition(":")
            if key in FIELDS:
                values[key] = int(rest.split()[0])
    except OSError:
        pass
    return values


def label(pid: int) -> str:
    try:
        words = Path(f"/proc/{pid}/cmdline").read_bytes().split(b"\0")
    except OSError:
        return ""
    return " ".join(word.decode(errors="replace") for word in words[:4]).strip()


def sample(session: Session) -> dict[str, dict[str, int]]:
    """Each process of the session that holds more than 4 MiB, by a short label, with its rollup."""
    found: dict[str, dict[str, int]] = {}
    for pid in processes_in_namespace(session.namespaces.get("pid")):
        values = rollup(pid)
        if values.get("Rss", 0) < 4096:
            continue
        name = label(pid)
        key = f"{pid}: {name[:90]}"
        found[key] = values
    return found


def totals(processes: dict[str, dict[str, int]]) -> dict[str, int]:
    return {field: sum(values.get(field, 0) for values in processes.values()) for field in FIELDS}


def compositor(processes: dict[str, dict[str, int]]) -> dict[str, int]:
    """The compositor: the process that holds the plugins, the one with the largest Pss_Anon among those named gnoblin."""
    named = {key: value for key, value in processes.items() if "gnoblin" in key}
    return max(named.values(), key=lambda values: values.get("Pss_Anon", 0), default={})


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--renderer", default="software", choices=("software", "gles", "vulkan"))
    parser.add_argument("--scale", type=float, default=1.0)
    parser.add_argument("--out", type=Path)
    args = parser.parse_args()
    stack = Stack.discover(desktop="plugins")
    libraries = {}
    for name, crate in ORDER:
        library = stack.shell_plugin(crate)
        if library is None:
            raise SystemExit(f"{crate} is not built (set BINGUX_SHELL_TARGET)")
        libraries[name] = library
    result: dict = {"renderer": args.renderer, "scale": args.scale, "steps": []}
    for count in range(len(ORDER) + 1):
        names = [name for name, _ in ORDER[:count]]
        config = SessionConfig(
            renderer=args.renderer,
            plugins=(
                Block("window-switcher", switch=False),
                Block("window-menu", switch=False),
                Block("alerts", switch=False),
                *(native_plugin(name, libraries[name]) for name in names),
            ),
        )
        artefacts = Path(tempfile.mkdtemp(prefix="shell-memory-"))
        with Session(
            stack, artefacts, name=f"memory-{count}", desktop="plugins", config=config, services=()
        ) as desktop:
            if args.scale != 1.0:
                output = desktop._objects("output")[0]["id"]
                desktop.gnoblinctl("output", "call", str(output), "apply", f"scale={args.scale}")
                time.sleep(1.5)
            desktop.wait_until(
                lambda: all(
                    next((row for row in desktop._gnoblin_json("plugin", "list") if row["name"] == n), {}).get("state")
                    == "running"
                    for n in names
                ),
                60,
                "the plugins to run",
            )
            time.sleep(6.0)
            idle = sample(desktop)
            call = lambda *a: desktop.gnoblinctl("plugin", "call", *a, check=False)  # noqa: E731
            if "osd" in names:
                call("osd::show", "audio-volume-high", "Volume", "50", "100")
            if "bingux-notifications" in names:
                desktop.run(
                    ["gdbus", "call", "--session", "--dest", "org.freedesktop.Notifications", "--object-path",
                     "/org/freedesktop/Notifications", "--method", "org.freedesktop.Notifications.Notify", "--",
                     "memory", "0", "", "Hello", "A body", "@as []", "{'urgency': <byte 1>}", "0"],
                    check=False,
                )  # fmt: skip
                call("notifications::history", "open")
            if "window-tools" in names:
                call("window-tools::intro", "show")
            time.sleep(1.5)
            if "window-tools" in names:
                call("window-tools::intro", "dismiss")
            if "notifications" in names:
                call("notifications::history", "close")
            time.sleep(4.0)
            used = sample(desktop)
        result["steps"].append(
            {
                "plugins": names,
                "idle": {"processes": idle, "total": totals(idle), "compositor": compositor(idle)},
                "used": {"processes": used, "total": totals(used), "compositor": compositor(used)},
            }
        )
    base = result["steps"][0]["idle"]["compositor"]
    previous = base
    for step in result["steps"][1:]:
        now = step["idle"]["compositor"]
        step["added_by_last_plugin_idle"] = {field: now.get(field, 0) - previous.get(field, 0) for field in FIELDS}
        previous = now
    text = json.dumps(result, indent=2)
    print(text)
    if args.out:
        args.out.write_text(text + "\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
