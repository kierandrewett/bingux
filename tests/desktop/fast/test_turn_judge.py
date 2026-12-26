"""The turn judge: what a log of slow turns says on a machine that takes CPU time from running threads.

Fed with log lines and canary lines, as the session harness reads them, so it needs no compositor. The cases are the ones the rule
was made for: a log with nothing but the machine's stalls passes, a defect that repeats fails whichever way it shows (a turn of 30 ms
again and again, or 70 ms each time, the size of a stall), and the report says which.
"""

from __future__ import annotations

import shutil
import subprocess
import time
from pathlib import Path

import pytest

from bxdesktop import logs
from bxdesktop.logs import Canary, TurnLog, judge_turns

pytestmark = pytest.mark.fast

REPO = Path(__file__).resolve().parents[3]


def slow_turn(cpu_us: int, plugin: str = "dock", write_cpu_us: int = 150, extra: str = "") -> str:
    """A `slow turn` line as the host logs it: the plugin's name is a field the compositor adds."""
    return (
        "WARN   compositor/core         shell: slow turn (budget 5000 us of cpu, writes apart): "
        f"total_us={cpu_us + 900} cpu_us={cpu_us + write_cpu_us} render_us=300 layout_us=100 paint_us=100 compare_us=10 write_us=400 "
        f"write_cpu_us={write_cpu_us} painted=1 pixels=2000 runnable_wait_us=800 voluntary_switches=1 forced_switches=2{extra} "
        f'generation=4 plugin="{plugin}"'
    )


def slow_write(write_cpu_us: int, plugin: str = "wallpaper") -> str:
    return (
        "WARN   compositor/core         shell: slow write (6 ms of cpu for each million pixels at most): "
        f"total_us={write_cpu_us + 400} cpu_us={write_cpu_us + 300} write_us={write_cpu_us + 100} write_cpu_us={write_cpu_us} "
        f'painted=1 pixels=2000000 runnable_wait_us=0 voluntary_switches=0 forced_switches=0 generation=4 plugin="{plugin}"'
    )


def timed_turn() -> str:
    return (
        "INFO   compositor/core         shell-turn total_us=700 cpu_us=600 render_us=300 write_cpu_us=100 painted=1 pixels=2000 "
        'runnable_wait_us=10 voluntary_switches=0 forced_switches=0 generation=4 plugin="dock"'
    )


def log_of(slow: list[str], timed: int) -> TurnLog:
    """A log with `timed` timed turns in all, of which `slow` are over their budget."""
    return TurnLog.from_lines([*slow, *[timed_turn() for _ in range(timed - len(slow))]])


def canary_text(bursts: int, stalls: int, work_us: int = 2000, excess_us: tuple[int, ...] = (61_000, 73_000)) -> str:
    """What the canary wrote over `bursts` bursts, `stalls` of them charged over the budget (the charges cycle through `excess_us`)."""
    lines = [f"canary start work_us={work_us} sleep_us=450000"]
    for at in range(stalls):
        burst = (at + 1) * bursts // (stalls + 1)
        lines.append(
            f"canary stall n={burst} at_ms={burst * 452} cpu_us={work_us + excess_us[at % len(excess_us)]} wall_us=70000"
        )
    lines.append(f"canary bursts n={bursts} at_ms={bursts * 452}")
    return "\n".join(lines) + "\n"


# A canary like the one on the shared build machine: 6% of 2 ms bursts hit by a stall of 61 to 73 ms.
SIXPERCENT = Canary.parse(canary_text(3000, 180, excess_us=(61_000, 65_000, 69_000, 73_000)))


def test_the_canary_is_read_from_its_lines():
    assert SIXPERCENT.bursts == 3000
    assert SIXPERCENT.stalls == 180
    assert SIXPERCENT.work_us == 2000
    assert SIXPERCENT.rate == pytest.approx(0.06)
    assert 0.06 < SIXPERCENT.rate_upper < 0.07
    # 180 stalls are enough to measure the quantum: the bands follow the machine, not the default.
    assert SIXPERCENT.quantum_us() == (61_000, 73_000, True)
    assert SIXPERCENT.bands_us() == [(55_000, 85_000), (116_000, 158_000)]


def test_a_canary_of_few_stalls_uses_the_default_quantum_and_the_bursts_count_without_a_stall():
    canary = Canary.parse(canary_text(500, 2))
    assert canary.quantum_us() == (*logs.DEFAULT_QUANTUM_US, False)
    # A heartbeat is the only line of a session in which nothing was charged over the budget.
    quiet = Canary.parse("canary start work_us=2000 sleep_us=450000\ncanary bursts n=64 at_ms=29000\n")
    assert (quiet.bursts, quiet.stalls, quiet.rate) == (64, 0, 0.0)
    # Few bursts say little: the upper bound is wide, and it is what the allowance is made of.
    assert quiet.rate_upper > 0.04


def test_a_machine_with_another_quantum_has_other_bands():
    short = Canary.parse(canary_text(1000, 40, excess_us=(18_000, 20_000, 22_000)))
    assert short.quantum_us() == (18_000, 22_000, True)
    assert short.bands_us() == [(12_000, 34_000), (30_000, 56_000)]
    # A quantum that a band of would start under twice the budget cannot be told from work: nothing is excused.
    tiny = Canary.parse(canary_text(1000, 40, excess_us=(6_000, 8_000)))
    assert tiny.bands_us() == []
    log = log_of([slow_turn(9_000)], 100)
    assert not judge_turns(log, tiny).ok


def test_a_log_of_nothing_but_stalls_passes():
    # 6000 timed turns, a stall rate of 6%: the machine explains about 360 turns charged a quantum, and the log has 150 of them,
    # spread over the plugins and the sizes a quantum and some work make (55 to 85 ms, and a few of two quanta).
    stalled = [
        slow_turn(cpu, plugin) for cpu, plugin in zip(range(58_000, 85_000, 180), ["dock", "osd", "wallpaper"] * 50)
    ]
    stalled += [slow_turn(130_000, "dock"), slow_turn(140_000, "osd"), slow_write(66_000)]
    verdict = judge_turns(log_of(stalled, 6000), SIXPERCENT)
    assert verdict.ok, verdict.report
    assert verdict.misses == ()
    assert verdict.stall_shaped == len(stalled)
    assert "PASS" in verdict.report
    assert "6.0%" in verdict.report and "55-85 ms" in verdict.report and "116-158 ms" in verdict.report


def test_a_log_with_nothing_slow_passes_with_or_without_a_canary():
    assert judge_turns(log_of([], 500), SIXPERCENT).ok
    assert judge_turns(log_of([], 500), None).ok
    assert judge_turns(TurnLog(), None).ok


def test_a_turn_of_30_ms_that_repeats_fails_and_is_named():
    repeating = [slow_turn(30_000 + 100 * at, "notifications") for at in range(6)]
    # Two stalls beside them change nothing: the 30 ms turns are what the machine does not explain.
    verdict = judge_turns(log_of([*repeating, slow_turn(70_000)], 3000), SIXPERCENT)
    assert not verdict.ok
    assert len(verdict.misses) == 6
    assert all(turn.plugin == "notifications" and turn.kind == "turn" for turn in verdict.misses)
    assert "FAIL" in verdict.report and "MISS notifications slow turn, 30.0 ms of cpu" in verdict.report
    assert "the code spent it" in verdict.report


def test_one_slow_turn_outside_the_bands_fails_whatever_the_stall_rate():
    for cpu in (5_400, 12_000, 54_000, 90_000, 110_000, 160_000):
        verdict = judge_turns(log_of([slow_turn(cpu)], 4000), SIXPERCENT)
        assert not verdict.ok, f"{cpu} us is in no band: {verdict.report}"
    for cpu in (56_000, 70_000, 84_000, 118_000, 150_000):
        assert judge_turns(log_of([slow_turn(cpu)], 4000), SIXPERCENT).ok, f"{cpu} us is a stall and its work"


def test_a_turn_that_costs_a_stall_every_time_fails_on_the_count():
    # 400 turns of 70 ms in 4000: each is inside the band, none fails alone, and the machine explains about 250 at most.
    always = [slow_turn(68_000 + at % 40 * 100) for at in range(400)]
    verdict = judge_turns(log_of(always, 4000), SIXPERCENT)
    assert not verdict.ok
    assert verdict.misses == ()
    assert verdict.stall_shaped == 400
    assert verdict.allowed < 400
    assert "400 stall-shaped turns, more than the" in verdict.report
    assert "the code spends the stall's time" in verdict.report
    # The same turns in a log of a thousand times the turns are the stall rate.
    assert judge_turns(log_of(always, 40_000), SIXPERCENT).ok


def test_the_allowance_is_the_stall_rate_over_the_timed_turns_and_three_deviations_and_two():
    canary = Canary.parse(canary_text(10_000, 0))  # a quiet machine: no stall in 10000 bursts
    quiet = judge_turns(log_of([slow_turn(70_000)] * 4, 1000), canary)
    # p is the upper bound for 0 of 10000 (about 0.02%): 0.2 turns expected in 1000, and the 2 the allowance always has.
    assert quiet.allowed == pytest.approx(0.0002 * 1000 + 3 * (0.0002 * 1000) ** 0.5 + 2, abs=0.3)
    assert not quiet.ok  # four stall-shaped turns on a machine that has none
    noisy = judge_turns(log_of([slow_turn(70_000)] * 4, 1000), SIXPERCENT)
    assert noisy.ok
    assert noisy.allowed > 4


def test_no_canary_leaves_only_the_two_the_allowance_always_has():
    verdict = judge_turns(log_of([slow_turn(70_000)] * 3, 4000), None)
    assert not verdict.ok
    assert "no canary ran" in verdict.report
    assert judge_turns(log_of([slow_turn(70_000)] * 2, 4000), None).ok


def test_a_slow_write_is_judged_on_the_write_and_a_turn_on_what_is_left_of_it():
    # 70 ms of CPU of which 66 are the write: the turn's own 4 ms are inside the budget, the write is a stall.
    taken_in_the_write = slow_write(66_000)
    assert judge_turns(log_of([taken_in_the_write], 4000), SIXPERCENT).ok
    # A write of 20 ms is over its budget by 14 ms and no stall: a miss.
    assert not judge_turns(log_of([slow_write(20_000)], 4000), SIXPERCENT).ok
    # The turn's CPU time is counted apart from the write: 12 ms of paint with a 66 ms write is a miss of 12 ms, not a stall of 78.
    mixed = slow_turn(12_000, write_cpu_us=66_000)
    verdict = judge_turns(log_of([mixed], 4000), SIXPERCENT)
    assert not verdict.ok
    assert verdict.misses[0].charged_us == 12_000


def test_a_stall_shaped_turn_that_also_slept_is_not_excused():
    awake = slow_turn(70_000)
    assert judge_turns(log_of([awake], 4000), SIXPERCENT).ok
    asleep = slow_turn(70_000).replace("total_us=70900", "total_us=190000")
    verdict = judge_turns(log_of([asleep], 4000), SIXPERCENT)
    assert not verdict.ok, "120 ms on neither a CPU nor the run queue is no stall of the machine"
    assert verdict.misses[0].asleep_us is not None and verdict.misses[0].asleep_us > 50_000


def test_the_lines_of_other_plugins_and_of_the_entry_are_read_too():
    entry = (
        "WARN   compositor/core         shell: slow turn (budget 5000 us of cpu, writes apart): entry of control-centre: "
        "cpu_us=71000 runnable_wait_us=0 voluntary_switches=0 forced_switches=1"
    )
    frames = (
        "WARN   compositor/core         shell: slow turn (budget 5000 us of cpu): window-frames turn=handle total_us=22000 "
        "cpu_us=21000 runnable_wait_us=12 voluntary_switches=0 forced_switches=0"
    )
    verdict = judge_turns(log_of([entry, frames], 3000), SIXPERCENT)
    assert [turn.plugin for turn in verdict.misses] == ["window-frames"]
    assert verdict.stall_shaped == 1
    parsed = [logs.SlowTurn.read(entry), logs.SlowTurn.read(frames)]
    assert [turn.plugin for turn in parsed] == ["control-centre", "window-frames"]


def test_a_report_counts_timed_turns_of_every_kind(tmp_path: Path):
    log = tmp_path / "gnoblin.log"
    log.write_text(
        "\n".join(
            [
                timed_turn(),
                timed_turn(),
                "INFO   compositor/core         window-frames-turn turn=sync total_us=300 cpu_us=250",
                "INFO   compositor/core         shell-entry plugin=dock cpu_us=900",
                "INFO   compositor/core         shell-first-paint node=3 render_us=100",
                slow_turn(70_000),
                "INFO   compositor/core         something else entirely",
            ]
        )
        + "\n"
    )
    report = logs.scan_logs({"gnoblin.log": log})
    assert report.turns.timed == 5
    assert len(report.turns.slow) == 1
    assert report.judge_turns(SIXPERCENT).ok


def test_the_canary_program_logs_its_start_and_a_heartbeat_and_nothing_else_on_a_quiet_machine(tmp_path: Path):
    compiler = shutil.which("cc")
    if compiler is None:
        pytest.skip("no C compiler")
    program = tmp_path / "stall-canary"
    subprocess.run(
        [
            compiler,
            "-std=gnu11",
            "-O1",
            "-Wall",
            "-Wextra",
            "-Werror",
            str(REPO / "tests/lib/stall-canary.c"),
            "-o",
            str(program),
        ],
        check=True,
    )
    log = tmp_path / "canary.log"
    with log.open("wb") as out:
        process = subprocess.Popen([str(program), "500", "3000"], stdout=out, stderr=subprocess.STDOUT)
        try:
            deadline = time.monotonic() + 20
            while time.monotonic() < deadline and "canary bursts" not in log.read_text():
                time.sleep(0.1)
        finally:
            process.kill()
            process.wait()
    text = log.read_text()
    assert text.startswith("canary start work_us=500 sleep_us=3000\n"), text
    assert "canary bursts n=8 " in text
    canary = Canary.parse(text)
    assert canary.bursts >= 8
    assert canary.work_us == 500
