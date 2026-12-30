#!/usr/bin/env python3
"""Fails when a session of a run logged plugin turns that the machine's stalls do not explain.

    tests/desktop/shell-budget.py ARTIFACT_DIR [--summary FILE] [--strict]

The host logs `shell: slow turn` (a turn whose CPU time, picture writes apart, passed the turn budget) and `shell: slow write`
(a picture write over its CPU budget for its size) at warning level, always (`bingux_shell_host::timing`, design/shell.md,
"Native plugins"). Every session of a run keeps its `gnoblin.log` under the artifact directory, and beside it the `canary.log` of
the stall canary that ran with the session (`tests/lib/stall-canary.c`). A virtual machine whose host is busy charges a running thread
CPU time it did not use, at random, so a slow turn is judged by repetition (`bxdesktop.logs.judge_sessions`): a kind of turn (a plugin
and the part of the turn the time went to) fails when it is slow more often than the stall rate that the canaries measured explains,
and one turn too long for any stall the canary saw fails alone. Each session is read with its own canary only.

Each session is judged, and so is the run as a whole (the sessions' turns pooled, the stalls expected for each session by its own
canary): a defect in one scenario repeats inside its session, one in the code every test runs repeats across the sessions. The first
picture of a node and the entry of a plugin happen too seldom in one session for a stall in them to say anything, so a session is
judged on them in the report only, and the run as a whole fails on them. This prints each session that has a turn over the budget with
the judge's verdict, the verdict on the run, and each kind's count; it exits 1 when a session or the run fails, and 77 (a skip, not a
pass) when every session's canary saw a machine too busy for a verdict.

`--strict`, or `BINGUX_BUDGET_GATE=1`, is the gate of an idle machine: any turn over the budget fails, and no canary excuses it.
`--summary FILE` writes what the judge read of the run (each session's `TurnLog.summary` and canary lines) as JSON, the trimmed copy
of a run's logs that a unit test keeps.
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from bxdesktop.logs import Canary, TurnLog, judge_sessions, measured_exponent, run_summary, strict_from_env  # noqa: E402

SKIPPED = 77


def session_logs(root: Path) -> list[Path]:
    """The compositor log of each session: `gnoblin.log`, or `gnoblin.jsonl` where a session has only that."""
    plain = sorted(root.rglob("gnoblin.log"))
    plain_dirs = {path.parent for path in plain}
    return plain + [path for path in sorted(root.rglob("gnoblin.jsonl")) if path.parent not in plain_dirs]


def main() -> int:
    root = Path(sys.argv[1])
    summary = Path(sys.argv[sys.argv.index("--summary") + 1]) if "--summary" in sys.argv else None
    strict = "--strict" in sys.argv or strict_from_env()
    logs = session_logs(root)
    sessions = {
        str(log.relative_to(root)): (
            TurnLog.from_lines(log.read_text(errors="replace").splitlines()),
            Canary.read(log.parent / "canary.log"),
        )
        for log in logs
    }
    # Each session is judged apart, at the power of the stall's length that the canaries of the whole run measured: one session has
    # too few stalls of the short bursts to measure it, and the machine is the same for all of them.
    run_exponent = None if strict else measured_exponent(canary for _, canary in sessions.values() if not canary.noisy)
    verdicts = {
        name: judge_sessions([pair], strict=strict, once=False, exponent=run_exponent)
        for name, pair in sessions.items()
    }
    for name, (turns, _) in sessions.items():
        if turns.slow:
            print(f"turn budget: {name}:\n{verdicts[name].report}")
    if summary:
        # One line for each session: the file is read by a person only in a diff.
        rows = run_summary(sessions.values())["sessions"]
        summary.write_text('{"sessions": [\n' + ",\n".join(json.dumps(row) for row in rows) + "\n]}\n")
    overall = judge_sessions(list(sessions.values()), strict=strict, once=True)
    timed = sum(turns.timed for turns, _ in sessions.values())
    slow = sum(len(turns.slow) for turns, _ in sessions.values())
    print(f"turn budget: read {len(logs)} session log(s) under {root}: {timed} timed turns, {slow} over the budget")
    print(f"turn budget: the run as a whole:\n{overall.report}")
    if overall.inconclusive:
        print("turn budget: INCONCLUSIVE (a skip, not a pass): the machine was too busy to judge the turns")
        return SKIPPED
    failed = [name for name, verdict in verdicts.items() if not verdict.ok]
    if failed or not overall.ok:
        print(
            f"turn budget: FAIL: {len(failed)} of {len(logs)} session(s) have turns the machine's stalls do not explain"
            + ("" if overall.ok else "; the run as a whole does not pass either")
        )
        for name in failed:
            print(f"turn budget: FAIL: {name}: " + ", ".join(kind.kind for kind in verdicts[name].failed))
        return 1
    how = "inside the budget" if strict else "explained by the machine's stalls or inside the budget"
    print(f"turn budget: PASS: every session's turns are {how}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
