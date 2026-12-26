#!/usr/bin/env python3
"""Fails when a session of a run logged plugin turns that the machine's stalls do not explain.

    tests/desktop/shell-budget.py ARTIFACT_DIR

The host logs `shell: slow turn` (a turn whose CPU time, picture writes apart, passed the turn budget) and `shell: slow write`
(a picture write over its CPU budget for its size) at warning level, always (`bingux_shell_host::timing`, design/shell.md,
"Native plugins"). Every session of a run keeps its `gnoblin.log` under the artifact directory, and beside it the `canary.log` of
the stall canary that ran with the session (`tests/lib/stall-canary.c`). A virtual machine whose host is busy charges a running thread
CPU time it did not use, in quanta of about 65 to 70 ms, so a slow turn is judged against the stall rate and quantum the canaries
measured on the machine (`bxdesktop.logs.judge_turns`): a turn outside the stall bands fails, and so does a session with more
stall-shaped turns than the stall rate explains. The canaries of every session of the run are pooled, since the machine's stall rate
is the machine's and a short session has few bursts.

This reads every session, prints each plugin's count and its worst turn, the judge's verdict on each session that has a turn over
the budget and on the run, and exits 1 when a session fails.
"""

from __future__ import annotations

import sys
from collections import defaultdict
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from bxdesktop.logs import Canary, SlowTurn, TurnLog, judge_turns  # noqa: E402


def session_logs(root: Path) -> list[Path]:
    """The compositor log of each session: `gnoblin.log`, or `gnoblin.jsonl` where a session has only that."""
    plain = sorted(root.rglob("gnoblin.log"))
    plain_dirs = {path.parent for path in plain}
    return plain + [path for path in sorted(root.rglob("gnoblin.jsonl")) if path.parent not in plain_dirs]


def main() -> int:
    root = Path(sys.argv[1])
    logs = session_logs(root)
    canary = Canary.pooled(Canary.read(log.parent / "canary.log") for log in logs)
    sessions = {
        str(log.relative_to(root)): TurnLog.from_lines(log.read_text(errors="replace").splitlines()) for log in logs
    }
    verdicts = {name: judge_turns(turns, canary) for name, turns in sessions.items()}
    found: dict[tuple[str, str], list[tuple[int, str]]] = defaultdict(list)
    for name, turns in sessions.items():
        for line in turns.slow:
            turn = SlowTurn.read(line)
            found[(turn.plugin, turn.kind)].append((turn.charged_us, name))
        if turns.slow:
            print(f"turn budget: {name}: {verdicts[name].report}")
    slow = sum(len(turns.slow) for turns in sessions.values())
    timed = sum(turns.timed for turns in sessions.values())
    print(f"turn budget: read {len(logs)} session log(s) under {root}: {timed} timed turns, {slow} over the budget")
    print(f"turn budget: canary of the run: {canary.describe()}")
    if not found:
        print("turn budget: no turn or write went over its budget")
        return 0
    for (plugin, kind), rows in sorted(found.items()):
        worst = max(rows)
        print(f"turn budget: {plugin}: {len(rows)} slow {kind}(s), worst {worst[0]} us of cpu in {worst[1]}")
    stall_shaped = sum(verdict.stall_shaped for verdict in verdicts.values())
    print(f"turn budget: {stall_shaped} of the {slow} are stall-shaped (the machine's stalls explain them)")
    failed = [name for name, verdict in verdicts.items() if not verdict.ok]
    if failed:
        print(
            f"turn budget: FAIL: {len(failed)} of {len(logs)} session(s) have turns the machine's stalls do not explain"
        )
        return 1
    print("turn budget: PASS: every session's turns are explained by the machine's stalls or inside the budget")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
