#!/usr/bin/env python3
"""Fails when any session of a run logged a plugin turn over the budget.

    tests/desktop/shell-budget.py ARTIFACT_DIR

The host logs `shell: slow turn` (a turn whose CPU time, picture writes apart, passed the turn budget) and `shell: slow write`
(a picture write over its CPU budget for its size) at warning level, always (`bingux_shell_host::timing`, design/shell.md,
"Native plugins"). Every session of a run keeps its `gnoblin.log` under the artifact directory; this reads them all, prints each
plugin's count and its worst turn, and exits 1 when there is any.
"""

from __future__ import annotations

import re
import sys
from collections import defaultdict
from pathlib import Path

LINE = re.compile(r"shell: slow (turn|write).*?\bcpu_us=(\d+)")
PLUGIN = re.compile(r"\bplugin=\"?([\w-]+)")


def main() -> int:
    root = Path(sys.argv[1])
    found: dict[tuple[str, str], list[tuple[int, str]]] = defaultdict(list)
    logs = sorted(root.rglob("gnoblin.log")) + sorted(root.rglob("gnoblin.jsonl"))
    for log in logs:
        for line in log.read_text(errors="replace").splitlines():
            if match := LINE.search(line):
                kind, cpu = match.groups()
                named = PLUGIN.search(line)
                plugin = named.group(1) if named else "?"
                found[(plugin, kind)].append((int(cpu), str(log.relative_to(root))))
    print(f"turn budget: read {len(logs)} session log(s) under {root}")
    if not found:
        print("turn budget: no turn or write went over its budget")
        return 0
    for (plugin, kind), rows in sorted(found.items()):
        worst = max(rows)
        print(f"turn budget: {plugin}: {len(rows)} slow {kind}(s), worst {worst[0]} us of cpu in {worst[1]}")
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
