"""The turn judge: what a log of slow turns says on a machine that takes CPU time from running threads.

Fed with log lines and canary lines, as the session harness reads them, so it needs no compositor. The cases are the ones the rule
was made for: stalls hit turns at random, at the rate the canary measures, so stalls spread over many kinds of turn pass; a defect
repeats on one kind of turn, whatever size it shows (30 ms again and again, or 70 ms, the size of a stall), so it fails and the report
names the kind; and a turn too long for any stall that the canary saw fails alone.
"""

from __future__ import annotations

import json
import random
import shutil
import subprocess
import time
from pathlib import Path

import pytest

from bxdesktop import logs
from bxdesktop.logs import Canary, TurnLog, judge_turns

pytestmark = pytest.mark.fast

REPO = Path(__file__).resolve().parents[3]
FIXTURES = Path(__file__).resolve().parent / "fixtures"

PLUGINS = ("dock", "osd", "wallpaper", "notifications", "top-bar", "switcher", "search", "control-centre")


def phases(cpu_us: int, part: str) -> str:
    """The phase fields of a host turn line whose time went to `part` (the rest is a few hundred microseconds)."""
    values = {name: 20 for name in ("render", "events", "reconcile", "deadlines", "requests", "tick", "other")}
    values[part] = cpu_us
    return " ".join(f"{name}_us={us}" for name, us in values.items())


def slow_turn(cpu_us: int, plugin: str = "dock", part: str = "render", write_cpu_us: int = 150, extra: str = "") -> str:
    """A `slow turn` line as the host logs it: the plugin's name is a field the compositor adds."""
    return (
        "WARN   compositor/core         shell: slow turn (budget 5000 us of cpu, writes apart): "
        f"total_us={cpu_us + 900} cpu_us={cpu_us + write_cpu_us} {phases(cpu_us, part)} "
        f"write_us=400 write_cpu_us={write_cpu_us} painted=1 pixels=2000 runnable_wait_us=800 voluntary_switches=1 "
        f'forced_switches=2{extra} generation=4 plugin="bingux-{plugin}"'
    )


def slow_write(write_cpu_us: int, plugin: str = "wallpaper") -> str:
    return (
        "WARN   compositor/core         shell: slow write (6 ms of cpu for each million pixels at most): "
        f"total_us={write_cpu_us + 400} cpu_us={write_cpu_us + 300} write_us={write_cpu_us + 100} write_cpu_us={write_cpu_us} "
        f'painted=1 pixels=2000000 runnable_wait_us=0 voluntary_switches=0 forced_switches=0 generation=4 plugin="bingux-{plugin}"'
    )


def timed_turn(plugin: str = "dock", part: str = "render", cpu_us: int = 600) -> str:
    return (
        f"INFO   compositor/core         shell-turn total_us={cpu_us + 100} cpu_us={cpu_us + 100} {phases(cpu_us, part)} "
        f'write_cpu_us=100 painted=1 pixels=2000 runnable_wait_us=10 voluntary_switches=0 forced_switches=0 generation=4 plugin="bingux-{plugin}"'
    )


def log_of(slow: list[str], timed: int, plugin: str = "dock", cpu_us: int = 600) -> TurnLog:
    """A log with `timed` timed turns in all, of which `slow` are over their budget; the rest are of one plugin and `cpu_us` each."""
    return TurnLog.from_lines([*slow, *[timed_turn(plugin, "render", cpu_us) for _ in range(timed - len(slow))]])


def canary_text(
    bursts: int, stalls: int, work_us: int = 2000, charged_us: tuple[int, ...] = (6_000, 20_000, 48_000)
) -> str:
    """What the canary wrote over `bursts` bursts, `stalls` of them charged over the budget (the charges cycle through `charged_us`)."""
    lines = [f"canary start work_us={work_us} sleep_us=450000"]
    for at in range(stalls):
        burst = (at + 1) * bursts // (stalls + 1)
        lines.append(
            f"canary stall n={burst} at_ms={burst * 452} cpu_us={charged_us[at % len(charged_us)]} wall_us=70000"
        )
    lines.append(f"canary bursts n={bursts} at_ms={bursts * 452}")
    return "\n".join(lines) + "\n"


# A canary like the one of a quiet minute on the shared build machine: 3.3% of 2 ms bursts charged over the budget, 6 to 48 ms.
QUIET = Canary.parse(canary_text(549, 18))
# One like a loaded minute: 6% of them, the charges of 61 to 73 ms that the first measurements found.
LOADED = Canary.parse(canary_text(3000, 180, charged_us=(63_000, 67_000, 71_000, 75_000)))


def stalls_over_kinds(canary: Canary, seed: int, timed: int = 40_000, parts_per_plugin: int = 3) -> TurnLog:
    """A log of `timed` turns spread over the plugins and the parts of a turn, and the slow turns that stalls at the canary's own rate
    (not its upper bound) make: the stall of each lands on a plugin and a part in proportion to the CPU time they take."""
    rng = random.Random(seed)
    kinds = [
        (plugin, part)
        for plugin in PLUGINS
        for part in ("render", "events", "requests", "reconcile")[:parts_per_plugin]
    ]
    weights = [rng.expovariate(1.0) for _ in kinds]
    cpu_of = {kind: rng.choice((300, 600, 1500, 2500)) for kind in kinds}
    log, expected = TurnLog(), 0.0
    for (plugin, part), weight in zip(kinds, weights, strict=True):
        turns = max(1, int(timed * weight / sum(weights)))
        cpu = cpu_of[plugin, part]
        # What `TurnLog.add` makes of that many identical timed lines, without parsing each.
        log.timed += turns
        log.turns[f"{plugin}/{part}"] = turns
        log.cpu_us[f"{plugin}/{part}"] = float(turns * cpu)
        log.risk[f"{plugin}/{part}"] = turns * (cpu / 1000) ** logs.HAZARD_EXPONENT
        expected += canary.rate / canary.rate_upper * canary.expected_stalls(log.risk[f"{plugin}/{part}"])
    stalls = rng.gauss(expected, expected**0.5)
    exposure = [log.risk[f"{plugin}/{part}"] for plugin, part in kinds]
    for _ in range(round(stalls)):
        [(plugin, part)] = rng.choices(kinds, exposure)
        log.add(slow_turn(rng.choice(canary.charged_us) + 2000, plugin, part))
    return log


def test_the_canary_is_read_from_its_lines():
    assert QUIET.bursts == 549
    assert QUIET.stalls == 18
    assert QUIET.work_us == 2000
    assert QUIET.rate == pytest.approx(18 / 549)
    assert QUIET.rate < QUIET.rate_upper < 0.05
    # A kind of turns that has as much exposure as one burst of the canary's work is expected to be hit at the canary's rate.
    assert QUIET.expected_stalls(2.0**logs.HAZARD_EXPONENT) == pytest.approx(QUIET.rate_upper)
    assert QUIET.expected_stalls(4 * 2.0**logs.HAZARD_EXPONENT) == pytest.approx(4 * QUIET.rate_upper)
    assert QUIET.largest_us == 48_000
    # No stall over 80 ms was seen, so the floor of 100 ms is the limit; a canary that saw a larger one moves it.
    assert QUIET.single_turn_limit_us == 100_000
    assert Canary.parse(canary_text(500, 4, charged_us=(150_000,))).single_turn_limit_us == 170_000


def test_a_canary_that_saw_no_stall_still_has_an_upper_bound_and_one_that_did_not_run_has_none():
    # A heartbeat is the only line of a session in which nothing was charged over the budget.
    quiet = Canary.parse("canary start work_us=2000 sleep_us=450000\ncanary bursts n=64 at_ms=29000\n")
    assert (quiet.bursts, quiet.stalls, quiet.rate) == (64, 0, 0.0)
    # Few bursts say little: the upper bound is wide, and it is what the allowance is made of.
    assert quiet.rate_upper > 0.04
    assert quiet.single_turn_limit_us == 100_000
    none = Canary()
    assert none.expected_stalls(100.0) == 0.0
    assert "no canary ran" in none.describe()
    pooled = Canary.pooled([quiet, none, Canary.parse(canary_text(100, 3))])
    assert (pooled.bursts, pooled.stalls, pooled.work_us) == (164, 3, 2000)


def test_stalls_at_the_canary_rate_spread_over_many_kinds_pass():
    # 40,000 timed turns over 24 kinds of turn: a few hundred slow turns, every one of them a stall at the rate the canary measured,
    # and the largest of a kind has a handful. The judge must not call one of them a defect, on any of the seeds.
    for canary in (QUIET, LOADED):
        for seed in range(40):
            log = stalls_over_kinds(canary, seed)
            assert len(log.slow) > 100, "the simulation makes stalls"
            verdict = judge_turns(log, canary)
            assert verdict.ok, f"seed {seed}: {verdict.report}"
            assert "PASS" in verdict.report


def test_a_kind_that_is_slow_in_30_percent_of_its_turns_fails_and_is_named():
    log = stalls_over_kinds(QUIET, 7)
    repeating = [slow_turn(30_000 + 100 * at, "notifications", "requests") for at in range(30)]
    timed = [timed_turn("notifications", "requests", 900) for _ in range(70)]
    verdict = judge_turns(TurnLog.pooled([log, TurnLog.from_lines([*repeating, *timed])]), QUIET)
    assert not verdict.ok
    named = [kind.kind for kind in verdict.failed]
    assert named == ["notifications/requests"]
    kind = verdict.failed[0]
    assert len(kind.slow) >= 30 and kind.turns >= 100
    assert kind.slow[0].charged_us >= kind.slow[-1].charged_us, "the slowest first"
    assert "FAIL notifications/requests: " in verdict.report
    assert " slow, " in verdict.report and "slowest: notifications/requests slow turn" in verdict.report
    assert "the code spent it" not in verdict.report, "no turn is too long for a stall: the count is what fails"


def test_a_kind_that_costs_a_stalls_size_every_time_fails_the_same_way():
    # 120 turns of 70 ms, each the size of a stall, all of the dock's renders: no one is too long, the kind is slow far too often.
    always = [slow_turn(68_000 + at % 40 * 100, "dock", "render") for at in range(120)]
    log = log_of(always, 4000)
    verdict = judge_turns(log, LOADED)
    assert not verdict.ok
    assert [kind.kind for kind in verdict.failed] == ["dock/render"]
    # The same turns among a thousand times the exposure are what the rate explains.
    log.risk = {kind: value * 1000 for kind, value in log.risk.items()}
    assert judge_turns(log, LOADED).ok


def test_one_turn_over_the_largest_canary_stall_plus_a_margin_fails_alone():
    assert judge_turns(log_of([slow_turn(90_000)], 4000), QUIET).ok
    for cpu in (101_000, 160_000, 300_000):
        verdict = judge_turns(log_of([slow_turn(cpu)], 4000), QUIET)
        assert not verdict.ok, f"{cpu} us is more than any stall of this machine: {verdict.report}"
        assert len(verdict.alone) == 1 and "ALONE dock/render slow turn" in verdict.report
    # The limit follows the machine: a canary that saw a stall of 140 ms excuses a turn of 150.
    big = Canary.parse(canary_text(1000, 20, charged_us=(30_000, 140_000)))
    assert big.single_turn_limit_us == 160_000
    assert judge_turns(log_of([slow_turn(150_000)], 4000), big).ok
    assert not judge_turns(log_of([slow_turn(300_000)], 4000), big).ok


def test_a_turn_of_30_ms_once_is_a_stall_and_thirty_times_is_not():
    assert judge_turns(log_of([slow_turn(30_000)], 4000, cpu_us=100), QUIET).ok
    verdict = judge_turns(log_of([slow_turn(30_000) for _ in range(30)], 4000, cpu_us=100), QUIET)
    assert not verdict.ok


def test_the_allowance_is_the_expected_stalls_and_three_deviations_and_two():
    canary = Canary.parse(canary_text(10_000, 0))  # a quiet machine: no stall in 10000 bursts
    # The rate at its upper bound for 0 stalls in 10000 bursts is about 0.02% of a burst.
    log = log_of([slow_turn(30_000)] * 4, 1000)
    verdict = judge_turns(log, canary)
    (kind,) = verdict.kinds
    assert kind.expected == pytest.approx(canary.expected_stalls(log.risk["dock/render"]))
    assert kind.allowed == pytest.approx(kind.expected + 3 * kind.expected**0.5 + 2)
    assert not verdict.ok  # four slow turns on a machine that has no stall
    assert judge_turns(log_of([slow_turn(30_000)] * 2, 1000), canary).ok


def test_no_canary_leaves_only_the_two_the_allowance_always_has():
    verdict = judge_turns(log_of([slow_turn(70_000)] * 3, 4000), None)
    assert not verdict.ok
    assert "no canary ran" in verdict.report
    assert judge_turns(log_of([slow_turn(70_000)] * 2, 4000), None).ok


def test_longer_turns_are_hit_more_often_than_their_time_says_and_a_slow_turn_adds_none():
    # Turns of 0.4 ms and of 3.1 ms (the lines' cpu, the picture write counted), a tenth as many of the long ones: 3.1 / 0.4 = 7.75 times
    # as long, so 7.75 ** 1.5 / 10 times the exposure.
    log = TurnLog.from_lines(
        [timed_turn("dock", "render", 3000) for _ in range(1000)]
        + [timed_turn("osd", "render", 300) for _ in range(10_000)]
    )
    long = sum(LOADED.expected_stalls(log.risk[kind]) for kind in log.risk if kind.startswith("dock/"))
    short = sum(LOADED.expected_stalls(log.risk[kind]) for kind in log.risk if kind.startswith("osd/"))
    assert long / short == pytest.approx(7.75**logs.HAZARD_EXPONENT / 10, rel=0.01)
    # A slow turn adds nothing: the time it was charged holds the stall, and it must not widen its own allowance.
    stalled = TurnLog.from_lines([slow_turn(70_000)])
    assert stalled.risk == {} and stalled.turns == {"dock/render": 1} and stalled.timed == 1


def test_a_slow_write_is_a_kind_of_its_own_and_a_turn_is_judged_on_what_is_left_of_it():
    # 70 ms of CPU of which 66 are the write: the turn's own 4 ms are inside the budget, the write is the stall: a kind `write`.
    verdict = judge_turns(log_of([slow_write(66_000)], 4000), QUIET)
    assert verdict.ok and [kind.kind for kind in verdict.kinds] == ["wallpaper/write"]
    # A write that repeats fails by its count.
    repeating = judge_turns(log_of([slow_write(20_000 + at) for at in range(25)], 4000), QUIET)
    assert [kind.kind for kind in repeating.failed] == ["wallpaper/write"]
    # The turn's CPU time is counted apart from the write: 12 ms of paint with a 66 ms write is a turn of 12 ms, not a stall of 78.
    mixed = logs.SlowTurn.read(slow_turn(12_000, write_cpu_us=66_000))
    assert mixed.charged_us == 12_000 and mixed.label == "dock/render"


def test_a_slow_turn_that_also_slept_fails_alone():
    awake = slow_turn(70_000)
    assert judge_turns(log_of([awake], 4000), LOADED).ok
    asleep = slow_turn(70_000).replace("total_us=70900", "total_us=190000")
    verdict = judge_turns(log_of([asleep], 4000), LOADED)
    assert not verdict.ok, "120 ms on neither a CPU nor the run queue is no stall of the machine"
    assert verdict.alone[0].asleep_us is not None and verdict.alone[0].asleep_us > 50_000


def test_the_kind_is_the_plugin_and_where_the_turn_spent_its_time():
    entry = (
        "WARN   compositor/core         shell: slow turn (budget 5000 us of cpu, writes apart): entry of control-centre: "
        "cpu_us=71000 runnable_wait_us=0 voluntary_switches=0 forced_switches=1"
    )
    frames = (
        "WARN   compositor/core         shell: slow turn (budget 5000 us of cpu): window-frames turn=handle total_us=22000 "
        'cpu_us=21000 runnable_wait_us=12 voluntary_switches=0 forced_switches=0 plugin="bingux-window-frames"'
    )
    parsed = [
        logs.SlowTurn.read(line)
        for line in (entry, frames, slow_turn(9_000, "osd", "tick"), slow_turn(9_000, "osd", "events"))
    ]
    assert [turn.label for turn in parsed] == [
        "control-centre/entry",
        "window-frames/handle",
        "osd/tick",
        "osd/events",
    ]
    log = TurnLog.from_lines(
        [
            "INFO   compositor/core         shell-entry plugin=control-centre cpu_us=900",
            'INFO   compositor/core         window-frames-turn turn=sync total_us=300 cpu_us=250 plugin="bingux-window-frames"',
            timed_turn("osd", "events", 400),
        ]
    )
    assert log.cpu_us["control-centre/entry"] == 900
    assert log.cpu_us["window-frames/sync"] == 250
    assert log.turns["osd/events"] == 1 and log.cpu_us["osd/events"] == pytest.approx(400)
    # The exposure of a turn (0.5 ms of cpu, 0.5 ** 1.5) is shared among its parts by their time: 400 of the 620 us are the events.
    assert log.risk["osd/events"] == pytest.approx(0.5**1.5 * 400 / 620, rel=0.01)


def test_the_logs_of_sessions_pool_into_one_log_of_the_run():
    one = log_of([slow_turn(30_000, "dock", "events")] * 2, 500)
    two = log_of([slow_turn(30_000, "dock", "events")] * 2, 500)
    run = TurnLog.pooled([one, two])
    assert (run.timed, len(run.slow)) == (1000, 4)
    assert run.risk["dock/events"] == one.risk["dock/events"] + two.risk["dock/events"]
    assert run.cpu_us["dock/render"] == one.cpu_us["dock/render"] + two.cpu_us["dock/render"]


def test_a_trimmed_line_is_read_as_the_line_it_was_cut_from():
    for line in (slow_turn(30_000, "osd", "events", extra=" components=Card:3.0:1"), slow_write(20_000)):
        cut = logs.trimmed(line)
        assert len(cut) < len(line) and "components=" not in cut
        whole, part = logs.SlowTurn.read(line), logs.SlowTurn.read(cut)
        assert (whole.label, whole.charged_us, whole.asleep_us, whole.kind) == (
            part.label,
            part.charged_us,
            part.asleep_us,
            part.kind,
        )
    log = stalls_over_kinds(QUIET, 3)
    again = TurnLog.from_summary(json.loads(json.dumps(log.summary())))
    assert (again.timed, again.turns, len(again.slow)) == (log.timed, log.turns, len(log.slow))
    assert judge_turns(again, QUIET).ok == judge_turns(log, QUIET).ok


def test_a_run_of_the_dock_tests_is_judged_and_the_two_kinds_that_repeat_are_named():
    """`fixtures/dock-gles-run.json` is what the judge read of one run of `session/test_dock.py` on the shared build machine (gles, 33
    tests, a load of 2 to 4, written by `shell-budget.py --summary`): 39,322 timed turns, 201 of them over the 5 ms budget, 5 to 55 ms
    each, with a canary that saw 20 stalls of 5 to 49 ms in 521 bursts. Most are the machine's: they are spread over the dock's ticks, its
    renders and its writes at about the rate the canary measures. Two kinds are not: the entry of the dock was slow in 13 of its 33
    sessions and the dock's `requests` turns in 24 of 102, 7 to 12 ms each time, which no stall of that machine explains."""
    data = json.loads((FIXTURES / "dock-gles-run.json").read_text())
    canary, run = Canary.parse(data["canary"]), TurnLog.from_summary(data)
    assert (canary.bursts, canary.stalls, run.timed, len(run.slow)) == (521, 20, 39_322, 201)
    verdict = judge_turns(run, canary)
    assert not verdict.ok and verdict.alone == ()
    assert [kind.kind for kind in verdict.failed] == ["dock/entry", "dock/requests"]
    ok = {kind.kind: kind for kind in verdict.kinds if kind.ok}
    # The kinds that the machine explains have most of the slow turns, far under the number its stall rate allows.
    assert {"dock/tick", "dock/render", "dock/write"} <= ok.keys()
    assert sum(len(kind.slow) for kind in ok.values()) == 164
    assert all(len(kind.slow) < kind.allowed for kind in ok.values())
    assert (
        "FAIL dock/requests: 102 timed turns" in verdict.report and "FAIL dock/entry: 33 timed turns" in verdict.report
    )
    # Without the two repeating kinds the run passes: what is left is the machine's.
    machine = TurnLog.from_summary({**data, "slow": [line for line in data["slow"] if "entry of dock" not in line]})
    machine.slow = [turn for turn in machine.slow if turn.label != "dock/requests"]
    assert judge_turns(machine, canary).ok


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
    assert report.judge_turns(LOADED).ok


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
