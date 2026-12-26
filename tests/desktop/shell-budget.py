#!/usr/bin/env python3
"""Fails when a session of a run logged plugin turns that the machine's stalls do not explain.

    tests/desktop/shell-budget.py ARTIFACT_DIR [--summary FILE]

The host logs `shell: slow turn` (a turn whose CPU time, picture writes apart, passed the turn budget) and `shell: slow write`
(a picture write over its CPU budget for its size) at warning level, always (`bingux_shell_host::timing`, design/shell.md,
"Native plugins"). Every session of a run keeps its `gnoblin.log` under the artifact directory, and beside it the `canary.log` of
the stall canary that ran with the session (`tests/lib/stall-canary.c`). A virtual machine whose host is busy charges a running thread
CPU time it did not use, at random, so a slow turn is judged by repetition (`bxdesktop.logs.judge_turns`): a kind of turn (a plugin
and the part of the turn the time went to) fails when it is slow more often than the stall rate that the canaries measured explains,
and one turn too long for any stall the canaries saw fails alone. The canaries of every session of the run are pooled, since the
machine's stall rate is the machine's and a short session has few bursts.

Each session is judged, and so is the run as a whole (the sessions' turns pooled): a defect in one scenario repeats inside its session,
one in the code every test runs repeats across the sessions. This prints each session that has a turn over the budget with the
judge's verdict, the verdict on the run, and each kind's count; it exits 1 when a session or the run fails. `--summary FILE` writes
what the judge read of the run (the pooled `TurnLog.summary`, and the pooled canary's lines) as JSON, the trimmed copy of a run's logs that a
unit test keeps.
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from bxdesktop.logs import Canary, TurnLog, judge_turns  # noqa: E402


def session_logs(root: Path) -> list[Path]:
    """The compositor log of each session: `gnoblin.log`, or `gnoblin.jsonl` where a session has only that."""
    plain = sorted(root.rglob("gnoblin.log"))
    plain_dirs = {path.parent for path in plain}
    return plain + [path for path in sorted(root.rglob("gnoblin.jsonl")) if path.parent not in plain_dirs]


def main() -> int:
    root = Path(sys.argv[1])
    summary = Path(sys.argv[sys.argv.index("--summary") + 1]) if "--summary" in sys.argv else None
    logs = session_logs(root)
    canary = Canary.pooled(Canary.read(log.parent / "canary.log") for log in logs)
    sessions = {
        str(log.relative_to(root)): TurnLog.from_lines(log.read_text(errors="replace").splitlines()) for log in logs
    }
    verdicts = {name: judge_turns(turns, canary) for name, turns in sessions.items()}
    for name, turns in sessions.items():
        if turns.slow:
            print(f"turn budget: {name}:\n{verdicts[name].report}")
    run = TurnLog.pooled(sessions.values())
    overall = judge_turns(run, canary)
    if summary:
        summary.write_text(json.dumps({"canary": canary.text(), **run.summary()}, indent=1) + "\n")
    print(
        f"turn budget: read {len(logs)} session log(s) under {root}: {run.timed} timed turns, {len(run.slow)} over the budget"
    )
    print(f"turn budget: the run as a whole:\n{overall.report}")
    failed = [name for name, verdict in verdicts.items() if not verdict.ok]
    if failed or not overall.ok:
        print(
            f"turn budget: FAIL: {len(failed)} of {len(logs)} session(s) have turns the machine's stalls do not explain"
            + ("" if overall.ok else "; the run as a whole does not pass either")
        )
        for name in failed:
            print(f"turn budget: FAIL: {name}: " + ", ".join(kind.kind for kind in verdicts[name].failed))
        return 1
    print("turn budget: PASS: every session's turns are explained by the machine's stalls or inside the budget")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
