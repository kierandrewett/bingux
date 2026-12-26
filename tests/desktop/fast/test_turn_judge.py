"""The turn judge: what a log of slow turns says on a machine that takes CPU time from running threads.

Fed with log lines and canary lines, as the session harness reads them, so it needs no compositor. The cases are the ones the rule
was made for: stalls hit turns at random, at the rate the canary measures, so stalls spread over many kinds of turn pass; a defect
repeats on one kind of turn, whatever size it shows (30 ms again and again, or 70 ms, the size of a stall), so it fails and the report
names the kind; and a turn too long for any stall that the canary saw fails alone. A turn that happens once for each node or plugin (a first
picture, an entry) is a kind of its own that may have the slow turns that the stalls alone give in all but a few runs, a kind slow in most of its
turns fails, what the stalls may excuse of a hot kind is capped, and `BINGUX_BUDGET_GATE=1` is the strict gate of an idle machine.
"""

from __future__ import annotations

import json
import os
import random
import shutil
import subprocess
import sys
import time
from pathlib import Path

import pytest

from bxdesktop import logs
from bxdesktop.logs import Canary, TurnLog, judge_sessions, judge_turns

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


def timed_turn(plugin: str = "dock", part: str = "render", cpu_us: int = 600, first_paints: int = 0) -> str:
    return (
        f"INFO   compositor/core         shell-turn total_us={cpu_us + 100} cpu_us={cpu_us + 100} {phases(cpu_us, part)} "
        f"write_cpu_us=100 painted=1 pixels=2000 first_paints={first_paints} runnable_wait_us=10 voluntary_switches=0 forced_switches=0 "
        f'generation=4 plugin="bingux-{plugin}"'
    )


def first_picture(cpu_us: int = 1500, plugin: str = "dock") -> str:
    """The line of a turn that gave a node its first picture, in time."""
    return timed_turn(plugin, "render", cpu_us, first_paints=1)


def slow_first_picture(cpu_us: int, plugin: str = "dock") -> str:
    """The `slow turn` line of a turn that gave a node its first picture."""
    return slow_turn(cpu_us, plugin, "render", extra=" first_paints=1")


def slow_entry(cpu_us: int, plugin: str = "dock") -> str:
    return (
        "WARN   compositor/core         shell: slow turn (budget 5000 us of cpu, writes apart): "
        f"entry of {plugin}: cpu_us={cpu_us} runnable_wait_us=20 voluntary_switches=1 forced_switches=0 "
        f'plugin="bingux-{plugin}"'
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
    # Turns that this canary's stalls hit in at most 1.2% of them: a hot kind that stalls slow more often than that is capped
    # (`EXCUSE_SHARE`), and none of the plugins' steady-state kinds is.
    cpus = [
        cpu for cpu in (150, 300, 600, 900, 1500, 2500) if canary.rate * (cpu / 2000) ** logs.HAZARD_EXPONENT <= 0.012
    ]
    cpu_of = {kind: rng.choice(cpus) for kind in kinds}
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
    # The limit of one turn alone is the ceiling, 1 s; a canary that saw a stall over half of it moves it to twice the stall.
    assert QUIET.single_turn_limit_us == logs.SINGLE_TURN_CEILING_US == 1_000_000
    assert Canary.parse(canary_text(500, 4, charged_us=(150_000,))).single_turn_limit_us == 1_000_000
    assert Canary.parse(canary_text(500, 4, charged_us=(600_000,))).single_turn_limit_us == 1_200_000


def test_a_canary_that_saw_no_stall_still_has_an_upper_bound_and_one_that_did_not_run_has_none():
    # A heartbeat is the only line of a session in which nothing was charged over the budget.
    quiet = Canary.parse("canary start work_us=2000 sleep_us=450000\ncanary bursts n=64 at_ms=29000\n")
    assert (quiet.bursts, quiet.stalls, quiet.rate) == (64, 0, 0.0)
    # Few bursts say little: the upper bound is wide, and it is what the allowance is made of.
    assert quiet.rate_upper > 0.04
    assert quiet.single_turn_limit_us == logs.SINGLE_TURN_CEILING_US
    none = Canary()
    assert none.expected_stalls(100.0) == 0.0
    assert "no canary ran" in none.describe()
    pooled = Canary.pooled([quiet, none, Canary.parse(canary_text(100, 3))])
    assert (pooled.bursts, pooled.stalls, pooled.work_us) == (164, 3, 2000)


def test_stalls_at_the_canary_rate_spread_over_many_kinds_pass():
    # 40,000 timed turns over 24 kinds of turn: some tens of slow turns, every one of them a stall at the rate the canary measured,
    # and the largest of a kind has a handful. The judge must not call one of them a defect, on any of the seeds.
    for canary in (QUIET, LOADED):
        for seed in range(40):
            log = stalls_over_kinds(canary, seed)
            assert len(log.slow) > 30, "the simulation makes stalls"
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
    # The same turns among five times as many are under the share the stalls may excuse (0.6%), and what the rate explains.
    assert judge_turns(log_of(always, 20_000), LOADED).ok


def test_one_turn_over_the_ceiling_fails_alone_and_turns_over_100_ms_are_counted_against_the_big_stalls_seen():
    # Two stalls of the machine's quantum (60 to 80 ms each) make a turn of 150 ms: a stall of this size is the machine's, once.
    for cpu in (90_000, 150_000, 300_000):
        assert judge_turns(log_of([slow_turn(cpu)], 4000), QUIET).ok
    # Over the ceiling no stall seen explains it.
    verdict = judge_turns(log_of([slow_turn(1_100_000)], 4000), QUIET)
    assert not verdict.ok and len(verdict.alone) == 1 and "ALONE dock/render slow turn" in verdict.report
    # The turns over 100 ms are a family: twenty of 150 ms in a run whose canary saw no stall over 48 ms are not the machine's, though
    # each of them is under the ceiling and the kind (`dock/render`) has room for them.
    many = judge_turns(log_of([slow_turn(150_000) for _ in range(20)], 4000), QUIET)
    assert not many.ok and many.failed == () and "turn(s) over 100 ms" in many.report
    # A canary that saw big stalls expects them: the same twenty turns are the share of its stalls that are over 100 ms.
    big = Canary.parse(canary_text(1000, 200, charged_us=(30_000, 150_000)))
    assert judge_turns(log_of([slow_turn(150_000) for _ in range(20)], 4000), big).ok
    assert Canary.parse(canary_text(500, 4, charged_us=(600_000,))).single_turn_limit_us == 1_200_000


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
    verdict = judge_turns(log_of([slow_write(66_000)], 4000, plugin="wallpaper"), QUIET)
    assert verdict.ok and [kind.kind for kind in verdict.kinds] == ["wallpaper/write"]
    # A write that repeats fails by its count.
    repeating = judge_turns(log_of([slow_write(20_000 + at) for at in range(25)], 4000, plugin="wallpaper"), QUIET)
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


def test_a_run_of_the_osd_tests_with_one_slow_first_picture_of_the_wallpaper_is_the_machines():
    """`fixtures/osd-gles-run.json` is what the judge read of one run of `session/test_osd.py` on the shared build machine at a load of 60
    to 90 (gles, 18 sessions, written by `shell-budget.py --summary`; its logs carry the `first_paints` field of a turn that gave a
    node its first picture). The canary charged 1,059 of 8,776 bursts of 2 ms (12.1%) and 172 of 5,412 of 0.5 ms, 5 to 148 ms each.
    144 timed turns, 8 over the budget, every one of them 67 to 73 ms of CPU: the size of the canary's stalls, in the OSD's ticks,
    renders, other turns and writes and in one of the wallpaper's 3 first pictures. That one took 5.9 ms for the same picture in another
    session, with the same pixels and the same wait for the write: it expected 0.12 stalls, and the rule that passed a once kind only at
    an expectation over 0.31 (`expected + 3 sqrt(expected) - 1`, never under 0) failed the run on it."""
    data = json.loads((FIXTURES / "osd-gles-run.json").read_text())
    sessions = logs.sessions_of_summary(data)
    pooled = Canary.pooled(canary for _, canary in sessions)
    assert (len(sessions), sum(turns.timed for turns, _ in sessions)) == (18, 144)
    assert (pooled.bursts, pooled.stalls, pooled.short_bursts, pooled.short_stalls) == (8776, 1059, 5412, 172)
    slow = [turn for turns, _ in sessions for turn in turns.slow]
    assert len(slow) == 8 and all(67_000 <= turn.charged_us <= 73_200 for turn in slow)
    verdict = judge_sessions(sessions)
    assert verdict.ok and verdict.alone == (), verdict.report
    kinds = {kind.kind: kind for kind in verdict.kinds}
    first = kinds["wallpaper/first"]
    assert first.once and (first.turns, len(first.slow)) == (3, 1)
    assert first.expected == pytest.approx(0.116, abs=0.005) and first.allowed == 1
    assert first.expected + 3 * first.expected**0.5 - 1 < len(first.slow), "the earlier allowance would have failed it"
    assert {"osd/tick", "osd/render", "osd/write", "osd/other"} <= kinds.keys() and all(
        kind.ok for kind in kinds.values()
    )
    # A second slow first picture of the wallpaper in the run is two of its three: the code's, not the machine's.
    again = json.loads(json.dumps(data))
    again["sessions"][1]["slow"].append(again["sessions"][0]["slow"][0])
    repeated = judge_sessions(logs.sessions_of_summary(again))
    assert not repeated.ok and [kind.kind for kind in repeated.failed] == ["wallpaper/first"]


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


def build_canary(tmp_path: Path) -> Path:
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
            "-pthread",
            str(REPO / "tests/lib/stall-canary.c"),
            "-o",
            str(program),
        ],
        check=True,
    )
    return program


def _bursts_so_far(text: str) -> int:
    canary = Canary.parse(text)
    return canary.bursts + canary.short_bursts


def run_canary(program: Path, tmp_path: Path, *args: str, bursts: int = 8) -> str:
    log = tmp_path / "canary.log"
    with log.open("wb") as out:
        process = subprocess.Popen([str(program), *args], stdout=out, stderr=subprocess.STDOUT)
        try:
            deadline = time.monotonic() + 20
            while time.monotonic() < deadline and _bursts_so_far(log.read_text()) < bursts:
                time.sleep(0.1)
        finally:
            process.kill()
            process.wait()
    return log.read_text()


def test_the_canary_program_logs_its_start_then_heartbeats_and_stalls_and_nothing_else(tmp_path: Path):
    # A heartbeat is written for every eighth burst that is not itself a stall, so on a loaded machine the sixteen bursts the test waits
    # for may be heartbeats, stalls or both: what is never there is a line of another kind.
    text = run_canary(build_canary(tmp_path), tmp_path, "500", "3000", "4", "0", bursts=16)
    lines = text.splitlines()
    assert lines[0].startswith("canary start work_us="), text
    assert lines[0].endswith(" sleep_us=3000 threads=4"), text
    assert all(line.startswith(("canary bursts n=", "canary stall n=")) for line in lines[1:]), text
    assert any(line.startswith(("canary bursts n=", "canary stall n=")) for line in lines[1:]), text
    canary = Canary.parse(text)
    assert canary.bursts >= 16 and canary.short_bursts == 0 and not canary.failed
    assert canary.work_us > 0 and canary.short_work_us == 0


def test_a_third_of_the_canarys_threads_run_the_short_bursts_and_say_so():
    # `canary_text` of the shipped format: 6 threads, 2 of them of 0.5 ms; their stalls name their own work.
    text = (
        "canary start work_us=2000 sleep_us=100000 threads=6 short_us=500\n"
        "canary stall n=3 at_ms=300 cpu_us=70000 wall_us=90000 work_us=2000 short=1\n"
        "canary stall n=7 at_ms=700 cpu_us=66000 wall_us=80000 work_us=500 short=3\n"
        "canary bursts n=16 at_ms=1600 short=5\n"
    )
    canary = Canary.parse(text)
    assert (canary.bursts, canary.work_us, canary.charged_us) == (11, 2000, (70_000,))
    assert (canary.short_bursts, canary.short_work_us, canary.short_charged_us) == (5, 500, (66_000,))
    assert Canary.parse(canary.text()) == canary, "the summary of a run keeps both lengths"
    pooled = Canary.pooled([canary, canary])
    assert (pooled.bursts, pooled.short_bursts, pooled.stalls, pooled.short_stalls) == (22, 10, 2, 2)


def test_the_canary_program_runs_bursts_of_two_lengths_when_it_is_asked_to(tmp_path: Path):
    text = run_canary(build_canary(tmp_path), tmp_path, "2000", "3000", "6", "400", bursts=32)
    assert " sleep_us=3000 threads=6 short_us=" in text.splitlines()[0], text
    canary = Canary.parse(text)
    assert canary.bursts >= 8 and canary.short_bursts >= 4, "two of six threads run the short bursts"
    assert canary.work_us > canary.short_work_us > 0, (
        "the work is a whole number of rounds of fresh memory, the short ones fewer"
    )


# ---- the turns that happen once for each node, plugin or session, and the kinds that are slow every time ---------------------------


def session_of(slow: list[str], steady: int, firsts: int = 3, entries: int = 0, cpu_us: int = 600) -> TurnLog:
    """One session: `steady` timed renders of `cpu_us`, `firsts` first pictures, `entries` entries, and the `slow` lines."""
    fast = [timed_turn("dock", "render", cpu_us) for _ in range(steady)]
    fast += [first_picture() for _ in range(firsts)]
    fast += ["INFO   compositor/core         shell-entry plugin=dock cpu_us=1800" for _ in range(entries)]
    return TurnLog.from_lines([*slow, *fast])


def test_a_slow_first_picture_fails_among_thousands_of_fast_turns_and_is_a_kind_of_its_own():
    # Four thousand steady renders and three first pictures, two of which took 30 ms (a canary like a quiet minute expects 0.1 stalls
    # for the first pictures, and one stall is allowed: the machine gives two in under 2% of runs). Counted with the steady renders
    # they were two slow turns of 4,004 and passed on the slack; the first pictures have no fast siblings, so they are their own kind.
    log = session_of([slow_first_picture(30_000)] * 2, 4000, firsts=2)
    assert log.turns["dock/first"] == 4 and log.turns["dock/render"] == 4000
    verdict = judge_turns(log, QUIET)
    assert not verdict.ok, verdict.report
    assert [kind.kind for kind in verdict.failed] == ["dock/first"]
    (kind,) = verdict.failed
    assert kind.once and kind.allowed == 1 and len(kind.slow) == 2
    assert "FAIL dock/first: 4 timed turns" in verdict.report and "the most that stalls alone give" in verdict.report
    # The same turns, not first pictures, are two of 4,004 steady renders, and a stall of the machine's size: they pass.
    steady = judge_turns(session_of([slow_turn(30_000)] * 2, 4000), QUIET)
    assert steady.ok and [kind.kind for kind in steady.kinds] == ["dock/render"]
    # One slow first picture is what the machine's stalls give in 6% of such runs, and passes.
    assert judge_turns(session_of([slow_first_picture(30_000)], 4000, firsts=2), QUIET).ok


def test_the_exposure_of_the_steady_state_is_not_credited_to_a_first_picture():
    few, many = session_of([], 100), session_of([], 100_000)
    assert many.risk["dock/render"] > 500 * few.risk["dock/render"]
    assert many.risk["dock/first"] == few.risk["dock/first"], "a first picture is exposed by its own time only"
    # So the allowance of the first pictures does not grow with the session that surrounds them.
    for steady in (100, 100_000):
        (kind,) = judge_turns(session_of([slow_first_picture(30_000)] * 2, steady), QUIET).failed
        assert kind.kind == "dock/first" and kind.expected == pytest.approx(
            QUIET.expected_stalls(session_of([], 1).risk["dock/first"])
        )


def test_a_slow_entry_fails_and_a_slow_first_turn_of_a_node_is_not_a_steady_render():
    verdict = judge_turns(session_of([slow_entry(9_000)] * 2, 4000, firsts=0, entries=3), QUIET)
    assert not verdict.ok and [kind.kind for kind in verdict.failed] == ["dock/entry"]
    assert verdict.failed[0].once
    one = judge_turns(session_of([slow_entry(9_000)], 4000, firsts=0, entries=3), QUIET)
    assert one.ok, "one slow entry is a stall's, in 12% of such runs"
    parsed = logs.SlowTurn.read(slow_first_picture(9_000))
    assert parsed.label == "dock/first" and parsed.charged_us == 9_000
    # The writes of a turn that painted a first picture are still a kind of their own.
    log = TurnLog.from_lines([timed_turn("dock", "render", 700, first_paints=1)])
    assert (
        set(log.cpu_us) == {"dock/first", "dock/write"}
        and log.turns["dock/first"] == 1
        and log.turns["dock/write"] == 1
    )


def test_a_first_picture_that_is_slow_in_every_session_fails_the_run_and_one_in_thirty_three_does_not():
    # Thirty-three sessions of the dock, each with its own canary (a quiet machine: 2% of the 2 ms bursts charged).
    canary = Canary.parse(canary_text(500, 10))
    every = [(session_of([slow_first_picture(8_000 + at)], 1200, entries=1), canary) for at in range(33)]
    verdict = judge_sessions(every)
    assert not verdict.ok and [kind.kind for kind in verdict.failed] == ["dock/first"]
    assert len(verdict.failed[0].slow) == 33 and verdict.failed[0].turns == 4 * 33
    # One session in thirty-three has a slow first picture, which is what a stall does about once in a run of this size.
    once = [(session_of([slow_first_picture(8_000)] if at == 4 else [], 1200, entries=1), canary) for at in range(33)]
    assert judge_sessions(once).ok
    # One session in four does not pass: the deviations only cover what the exposure of the run expects.
    quarter = [
        (session_of([slow_first_picture(8_000)] if at % 4 == 0 else [], 1200, entries=1), canary) for at in range(33)
    ]
    assert not judge_sessions(quarter).ok
    # A run judged session by session leaves the once kinds to the run (`once=False`): a session's report lists them, and never fails them.
    # A session with two slow first pictures (the most that stalls give in all but 2% of runs of this size is one) fails when judged alone.
    two = [(session_of([slow_first_picture(8_000), slow_first_picture(8_001)], 1200, entries=1), canary)]
    alone = judge_sessions(two, once=False)
    assert alone.ok and "info dock/first" in alone.report
    assert not judge_sessions(two).ok


def test_a_kind_that_is_slow_in_most_of_its_turns_fails_whatever_it_is_allowed():
    # Two turns, both slow: a kind of two turns has no majority to speak of (two of two is chance in a run of many such kinds) and the
    # slack of 2 passes them; the run that pools the kind over its sessions is what sees a defect that repeats.
    both = judge_turns(log_of([slow_turn(12_000, "osd", "events")] * 2, 2, plugin="osd"), LOADED)
    assert both.ok and not both.kinds[0].mostly_slow
    # With the turns of a majority (SMALL_KIND_TURNS or more) the share counts whatever the allowance: 8 of 12.
    turn = logs.SlowTurn.read(slow_turn(12_000, "osd", "events"))
    assert logs.KindVerdict("osd/events", 12, (turn,) * 8, 0.0, 6.0, 20.0).mostly_slow
    assert not logs.KindVerdict("osd/events", 9, (turn,) * 8, 0.0, 6.0, 20.0).mostly_slow
    # Five of seven in a kind that has so few turns.
    most = TurnLog.from_lines(
        [
            *[slow_turn(9_000, "search", "requests") for _ in range(5)],
            *[timed_turn("search", "requests", 900) for _ in range(2)],
        ]
    )
    assert not judge_turns(most, LOADED).ok
    # One slow turn in a kind of one is a stall as far as anyone can tell, and passes on the slack.
    assert judge_turns(log_of([slow_turn(12_000, "osd", "events")], 1, plugin="osd"), LOADED).ok
    # A plugin that is slow on its only turn of each of five kinds: each kind passes on its slack, and the plugin is slow in all its turns.
    parts = ("render", "events", "requests", "tick", "reconcile")
    every = TurnLog.from_lines(
        [slow_turn(8_000, "search", part) for part in parts] + [timed_turn("dock", "render", 600) for _ in range(5000)]
    )
    verdict = judge_turns(every, LOADED)
    assert not verdict.ok and verdict.failed == ()
    assert "plugin(s) slow in most of their timed turns: search (5 of 5)" in verdict.report
    # The same turns among the plugin's thousands of fast ones are stalls.
    spread = TurnLog.from_lines(
        [slow_turn(8_000, "search", part) for part in parts]
        + [timed_turn("search", part, 600) for part in parts for _ in range(2000)]
    )
    assert judge_turns(spread, LOADED).ok


def test_what_the_stalls_may_excuse_of_a_hot_kind_is_capped_and_a_regression_of_three_percent_fails_on_a_loaded_machine():
    # A canary charged in 9% of its bursts, at 63 to 67 ms: 5,000 timed turns of 1 ms are expected to be slow in some 3% of them, and with
    # the deviations and the slack the allowance is over 3%, so that a regression of 3% passed.
    busy = Canary.parse(canary_text(2000, 180, charged_us=(63_000, 67_000)))
    assert not busy.noisy
    fast = 5000
    stalls = busy.expected_stalls(session_of([], fast, firsts=0, cpu_us=900).risk["dock/render"])
    uncapped = stalls + logs.ALLOWANCE_DEVIATIONS * stalls**0.5 + logs.ALLOWANCE_SLACK
    assert uncapped > 0.03 * fast, f"without the cap {uncapped:.0f} of {fast} are allowed"
    regression = session_of(
        [slow_turn(8_000 + at, "dock", "render") for at in range(150)], fast - 150, firsts=0, cpu_us=900
    )
    assert regression.turns["dock/render"] == fast >= logs.HOT_TURNS
    verdict = judge_turns(regression, busy)
    assert not verdict.ok and [kind.kind for kind in verdict.failed] == ["dock/render"]
    assert verdict.failed[0].allowed == logs.EXCUSE_SHARE * fast + logs.ALLOWANCE_SLACK < 150
    # A share under the cap and under what the rate explains passes: 2% of the turns, and the same count in ten times the turns.
    assert judge_turns(
        session_of([slow_turn(8_000, "dock", "render")] * 100, fast - 100, firsts=0, cpu_us=900), busy
    ).ok
    spread = session_of(
        [slow_turn(8_000 + at, "dock", "render") for at in range(150)], 10 * fast - 150, firsts=0, cpu_us=900
    )
    assert judge_turns(spread, busy).ok
    # A kind of a few hundred turns is not capped: the stalls that land outside every measured part of a turn are charged to `other`,
    # whose few long turns are hit often (the dock's run: 15 of 160).
    other = TurnLog.from_lines(
        [slow_turn(15_000 + at, "dock", "other") for at in range(15)]
        + [timed_turn("dock", "other", 3000) for _ in range(145)]
    )
    assert other.turns["dock/other"] == 160 and judge_turns(other, QUIET).ok


def test_the_strict_gate_of_an_idle_machine_fails_any_turn_over_the_budget(monkeypatch):
    # A turn of 5.5 ms among thousands of fast ones: inside what a stall rate allows, and on an idle machine nothing excuses it.
    log = session_of([slow_turn(5_500)], 4000)
    assert judge_turns(log, LOADED).ok
    strict = judge_turns(log, LOADED, strict=True)
    assert (
        not strict.ok
        and strict.strict
        and "STRICT" in strict.report
        and "turn over the budget on an idle machine" in strict.report
    )
    assert [kind.kind for kind in strict.failed] == ["dock/render"]
    # No slow turn, no failure; and a session with no canary is strict the same way.
    assert judge_turns(session_of([], 4000), None, strict=True).ok
    assert not judge_turns(log, None, strict=True).ok
    # The environment variable of the old gate is the same option.
    monkeypatch.setenv("BINGUX_BUDGET_GATE", "1")
    assert not judge_turns(log, LOADED).ok
    assert judge_turns(log, LOADED, strict=False).ok
    monkeypatch.setenv("BINGUX_BUDGET_GATE", "0")
    assert judge_turns(log, LOADED).ok
    # A busy machine does not make the strict gate inconclusive: the option says the machine is idle.
    noisy = Canary.parse(canary_text(400, 160))
    assert noisy.noisy and not judge_turns(log, noisy, strict=True).inconclusive


def test_a_machine_that_charges_a_quarter_of_the_bursts_is_inconclusive_and_skips_the_test():
    noisy = Canary.parse(canary_text(400, 140, charged_us=(40_000, 60_000)))
    assert noisy.noisy and not QUIET.noisy and not LOADED.noisy
    log = session_of([slow_turn(70_000)] * 30, 4000)
    verdict = judge_turns(log, noisy)
    assert verdict.inconclusive and verdict.ok and "INCONCLUSIVE" in verdict.report
    with pytest.raises(pytest.skip.Exception):
        verdict.assert_ok()
    # A session too short to say (fewer than 20 bursts) is not noisy; a noisy session among quiet ones is left out of the run.
    assert not Canary.parse(canary_text(10, 8)).noisy
    mixed = judge_sessions([(log, noisy), (session_of([], 4000), QUIET)])
    assert not mixed.inconclusive and mixed.ok and "1 of 2 session(s) left out" in mixed.report
    assert judge_sessions([(log, noisy), (log, noisy)]).inconclusive


def test_each_session_is_read_with_its_own_canary_and_a_noisy_one_does_not_excuse_a_quiet_one():
    steady = [timed_turn("dock", "events", 900) for _ in range(300)]
    repeating = [slow_turn(25_000 + at, "dock", "events") for at in range(12)]
    quiet_session = TurnLog.from_lines([*repeating, *steady])
    loud_session = TurnLog.from_lines([*steady * 40, *[slow_turn(60_000, "dock", "events")] * 4])
    quiet = Canary.parse(canary_text(500, 2))
    loud = Canary.parse(canary_text(500, 90))  # 18%: a busy minute, but under the ceiling
    assert not loud.noisy
    # The session's own canary: the defect fails. The canary of the run pooled (what the first judge used for every session) excuses it.
    own = judge_sessions([(quiet_session, quiet)])
    assert not own.ok and [kind.kind for kind in own.failed] == ["dock/events"]
    assert judge_turns(quiet_session, Canary.pooled([loud, quiet])).ok, (
        "the pooled rate of a loud minute excuses a quiet session"
    )
    # A run reads each session by its own: the stalls expected for a kind are the sum of each session's own.
    together = judge_sessions([(loud_session, loud), (quiet_session, quiet)])
    (kind,) = (kind for kind in together.kinds if kind.kind == "dock/events")
    assert kind.expected == pytest.approx(
        loud.expected_stalls(loud_session.risk["dock/events"])
        + quiet.expected_stalls(quiet_session.risk["dock/events"])
    )
    # Not the pooled canary applied to both: the loud session's exposure is judged at the loud rate, the quiet one's at the quiet rate.
    pooled = Canary.pooled([loud, quiet]).expected_stalls(
        loud_session.risk["dock/events"] + quiet_session.risk["dock/events"]
    )
    assert kind.expected != pytest.approx(pooled)


def test_a_summary_of_sessions_is_read_back_as_the_sessions_it_was_made_from():
    sessions = [
        (session_of([slow_first_picture(9_000)], 300, entries=1), Canary.parse(canary_text(100, 1))),
        (session_of([], 300), Canary.parse(canary_text(80, 0))),
    ]
    again = logs.sessions_of_summary(json.loads(json.dumps(logs.run_summary(sessions))))
    assert [(t.timed, len(t.slow), t.turns) for t, _ in again] == [(t.timed, len(t.slow), t.turns) for t, _ in sessions]
    assert [c.bursts for _, c in again] == [100, 80]
    assert judge_sessions(again).ok == judge_sessions(sessions).ok
    # The first judge's summary of one pooled run is a single session.
    data = json.loads((FIXTURES / "dock-gles-run.json").read_text())
    (pooled,) = logs.sessions_of_summary(data)
    assert pooled[0].timed == 39_322 and pooled[1].bursts == 521


def run_budget(tmp_path: Path, *args: str, env: dict[str, str] | None = None) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, str(REPO / "tests/desktop/shell-budget.py"), str(tmp_path), *args],
        capture_output=True,
        text=True,
        env={**{k: v for k, v in os.environ.items() if k != "BINGUX_BUDGET_GATE"}, **(env or {})},
    )


def write_session(root: Path, name: str, lines: list[str], canary: str) -> None:
    (root / name).mkdir(parents=True)
    (root / name / "gnoblin.log").write_text("\n".join(lines) + "\n")
    (root / name / "canary.log").write_text(canary)


def test_shell_budget_fails_a_first_picture_that_repeats_skips_a_noisy_run_and_honours_the_strict_gate(tmp_path: Path):
    steady = [timed_turn("dock", "render", 600) for _ in range(1200)]
    firsts = [first_picture() for _ in range(3)]
    canary = canary_text(500, 10)
    clean, defect, single = tmp_path / "clean", tmp_path / "defect", tmp_path / "single"
    for at in range(12):
        write_session(clean, f"s{at}", [*steady, *firsts], canary)
        write_session(defect, f"s{at}", [slow_first_picture(8_000 + at), *steady, *firsts], canary)
        write_session(single, f"s{at}", [*([slow_first_picture(8_000)] if at == 3 else []), *steady, *firsts], canary)
    done = run_budget(clean)
    assert done.returncode == 0 and "turn budget: PASS" in done.stdout, done.stdout
    failed = run_budget(defect)
    assert failed.returncode == 1 and "FAIL dock/first" in failed.stdout, failed.stdout
    # The session reports list the first pictures and leave them to the run: nothing of them fails a session.
    assert "FAIL: s3:" not in failed.stdout and "turn budget: FAIL: 0 of 12 session(s)" in failed.stdout
    assert run_budget(single).returncode == 0, "one slow first picture in twelve sessions is within what a stall does"
    # On an idle machine it fails: the strict gate is an option of the tool and of the environment.
    assert run_budget(single, "--strict").returncode == 1
    assert run_budget(single, env={"BINGUX_BUDGET_GATE": "1"}).returncode == 1
    # A canary that was charged in a third of its bursts is a machine too busy to judge: a skip (77), which no run counts as a pass.
    busy = tmp_path / "busy"
    for at in range(3):
        write_session(busy, f"s{at}", [slow_first_picture(8_000), *steady, *firsts], canary_text(300, 120))
    skipped = run_budget(busy)
    assert skipped.returncode == 77 and "INCONCLUSIVE" in skipped.stdout, skipped.stdout


# ---- the sleep of a turn, and the power of the length that the canary measures --------------------------------------------------------


def asleep_turn(cpu_us: int, asleep_us: int, voluntary: int | None = 1) -> str:
    """A slow turn line that was `asleep_us` on neither a CPU nor the run queue and gave up its CPU `voluntary` times."""
    line = slow_turn(cpu_us).replace(f"total_us={cpu_us + 900}", f"total_us={cpu_us + 150 + 800 + asleep_us}")
    return line.replace("voluntary_switches=1", f"voluntary_switches={voluntary}" if voluntary is not None else "")


def unmeasured_turn(cpu_us: int) -> str:
    """A slow turn line of a host that could not read the thread's scheduler figures (`bingux_shell_host::timing::UNMEASURED_FIELD`)."""
    return slow_turn(cpu_us).replace(
        "runnable_wait_us=800 voluntary_switches=1 forced_switches=2", "scheduler_unmeasured=1"
    )


def test_a_slow_turn_with_no_scheduler_figures_is_inconclusive_and_not_a_turn_that_never_blocked():
    line = unmeasured_turn(70_000)
    turn = logs.SlowTurn.read(line)
    assert turn.unmeasured and turn.asleep_us is None and turn.voluntary is None
    assert not logs.SlowTurn.read(slow_turn(70_000)).unmeasured
    # The marker survives the trimmed copy a summary keeps.
    assert logs.SlowTurn.read(logs.trimmed(line)).unmeasured
    # Alone it is a stall's size, which the machine gives, but the judge has not seen whether the code waited: not a pass.
    verdict = judge_turns(log_of([line], 4000), LOADED)
    assert verdict.ok and verdict.inconclusive
    assert "INCONCLUSIVE" in verdict.report and "scheduler_unmeasured" in verdict.report
    with pytest.raises(pytest.skip.Exception):
        verdict.assert_ok()
    # A turn that is measured gives the plain pass, and a failure is still a failure whatever is unmeasured.
    assert not judge_turns(log_of([slow_turn(70_000)], 4000), LOADED).inconclusive
    failing = judge_turns(log_of([line, *[slow_turn(8_000) for _ in range(300)]], 4000), QUIET)
    assert not failing.ok and not failing.inconclusive
    # The idle machine's strict gate fails any slow turn, measured or not.
    assert not judge_turns(log_of([line], 4000), LOADED, strict=True).ok


def test_a_turn_that_blocked_once_and_woke_late_is_a_slow_turn_of_its_kind_and_one_that_slept_longer_is_the_codes():
    # 70 ms asleep with one voluntary switch is what a thread that blocked for a moment and was woken late looks like on the loaded
    # build machine (87 of 7,384 such turns): it is counted in its kind like a stall.
    once = judge_turns(log_of([asleep_turn(6_000, 70_000)], 4000), LOADED)
    assert once.ok and once.alone == () and [kind.kind for kind in once.kinds] == ["dock/render"]
    # A hundred of them (2.5% of the turns) are not chance: the kind fails, by its count, not as a single turn the code spent.
    repeated = judge_turns(log_of([asleep_turn(6_000, 70_000) for _ in range(100)], 4000), QUIET)
    assert not repeated.ok and repeated.alone == () and [kind.kind for kind in repeated.failed] == ["dock/render"]
    # Over the limit of a slow callback it is the code's whatever the switches: the machine's late wake went to 100 ms once in 7,384.
    for voluntary in (0, 1, 2):
        long = judge_turns(log_of([asleep_turn(6_000, 120_000, voluntary)], 4000), LOADED)
        assert not long.ok and len(long.alone) == 1
    # With more switches than a slow callback excuses, or none said, half the limit is enough.
    for voluntary in (3, 9, None):
        many = judge_turns(log_of([asleep_turn(6_000, 70_000, voluntary)], 4000), LOADED)
        assert not many.ok and len(many.alone) == 1, voluntary
    # Under half the limit it never fails alone.
    assert judge_turns(log_of([asleep_turn(6_000, 40_000, 9)], 4000), LOADED).alone == ()


def test_the_power_of_the_length_is_measured_from_bursts_of_two_lengths_and_read_at_its_upper_bound():
    # The run on the loaded build machine: 2 ms bursts hit in 1,507 of 31,851 and 0.5 ms bursts in 363 of 33,186: a power of 1.05.
    measured = Canary(31_851, 2000, (70_000,) * 1507, 33_186, 500, (66_000,) * 363)
    assert logs.measured_exponent([measured]) == pytest.approx(1.12, abs=0.02)
    # With fewer than EXPONENT_MIN_STALLS of either length, or none of the short bursts, nothing is measured: the largest power.
    assert logs.measured_exponent([Canary(31_851, 2000, (70_000,) * 1507, 33_186, 500, (66_000,) * 29)]) == 1.5
    assert logs.measured_exponent([Canary(31_851, 2000, (70_000,) * 1507)]) == 1.5
    assert logs.measured_exponent([QUIET]) == 1.5
    # Bursts a quarter as long hit 8 times less: a power of 1.5, the largest. Fewer than that is never read under 1.
    steep = Canary(10_000, 2000, (70_000,) * 400, 10_000, 500, (66_000,) * 50)
    assert logs.measured_exponent([steep]) == 1.5
    flat = Canary(10_000, 2000, (70_000,) * 400, 10_000, 500, (66_000,) * 400)
    assert logs.measured_exponent([flat]) == 1.0
    # The exposure is read between the kind's CPU time (power 1) and its power 1.5 sum, by the power.
    log = TurnLog.from_lines([timed_turn("dock", "render", 900) for _ in range(400)])
    rate = measured.rate_upper
    assert measured.expected_stalls(log.risk["dock/render"], log.linear["dock/render"], 1.0) == pytest.approx(
        rate * log.linear["dock/render"] / 2
    )
    assert measured.expected_stalls(log.risk["dock/render"], log.linear["dock/render"], 1.5) == pytest.approx(
        rate * log.risk["dock/render"] / 2**1.5
    )
    assert measured.expected_stalls(log.risk["dock/render"]) == measured.expected_stalls(
        log.risk["dock/render"], log.linear["dock/render"], 1.5
    )


def test_a_hot_kind_slow_as_often_as_the_measured_stalls_say_passes_and_one_over_them_fails():
    # Ten sessions of one run, each with a canary of 650 long bursts (31 stalls, 4.8%) and 330 short ones (4 stalls, 1.2%): over the run
    # the short bursts have 40 stalls, so the power is measured (1.19) and a kind of 4,000 renders of 1 ms is expected to be slow in
    # about 2.9% of them, which is more than the 2% a hot kind may have without it (`EXCUSE_SHARE`).
    canary = Canary(650, 2000, (70_000,) * 31, 330, 500, (66_000,) * 4)
    assert logs.measured_exponent([canary] * 10) == pytest.approx(1.19, abs=0.02)

    def run(slow_in_a_session: int, canary: Canary) -> logs.TurnVerdict:
        session = session_of(
            [slow_turn(8_000 + at, "dock", "render") for at in range(slow_in_a_session)],
            400 - slow_in_a_session,
            firsts=0,
            cpu_us=900,
        )
        return judge_sessions([(session, canary)] * 10)

    passes = run(10, canary)
    assert passes.ok, passes.report
    assert "a stall hit a turn at the power 1.19 of its length" in passes.report
    (kind,) = passes.kinds
    assert kind.turns == 4000 and len(kind.slow) == 100 and kind.allowed > 0.02 * 4000 + logs.ALLOWANCE_SLACK
    # 4% of the renders is over what these stalls explain.
    assert not run(16, canary).ok
    # The same canary without the short bursts measures nothing: the power is 1.5 and the 2% share caps what the stalls may excuse.
    long_only = Canary(650, 2000, (70_000,) * 31)
    capped = run(10, long_only)
    assert not capped.ok and capped.kinds[0].allowed == logs.EXCUSE_SHARE * 4000 + logs.ALLOWANCE_SLACK


def test_a_session_judged_apart_is_read_at_the_power_its_whole_run_measured(tmp_path: Path):
    # Ten sessions of one run, as above: the power is 1.19 over the run, and one session has 4 stalls of the short bursts, too few to
    # measure it. A session of 1,200 dock renders of 0.9 ms with 30 slow (2.5%) is what these stalls give about as often as not.
    canary = Canary(650, 2000, (70_000,) * 31, 330, 500, (66_000,) * 4)
    power = logs.measured_exponent([canary] * 10)

    def session(slow: int) -> TurnLog:
        slow_lines = [slow_turn(8_000 + at, "dock", "render") for at in range(slow)]
        return session_of(slow_lines, 1200 - slow, firsts=0, cpu_us=900)

    alone = judge_sessions([(session(30), canary)], once=False)
    assert not alone.ok and alone.failed[0].allowed == logs.EXCUSE_SHARE * 1200 + logs.ALLOWANCE_SLACK
    read = judge_sessions([(session(30), canary)], once=False, exponent=power)
    assert read.ok and "(measured over the whole run)" in read.report, read.report
    # A regression is still one: 5% of the renders is over what the run's stalls explain at the run's power.
    assert not judge_sessions([(session(60), canary)], once=False, exponent=power).ok
    # The strict gate of an idle machine reads no power at all.
    assert not judge_sessions([(session(30), canary)], once=False, strict=True, exponent=power).ok
    # `shell-budget.py` does it for each session of a directory of sessions.
    for at in range(10):
        lines = [
            *(slow_turn(8_000 + n, "dock", "render") for n in range(30)),
            *(timed_turn(cpu_us=900) for _ in range(1170)),
        ]
        write_session(tmp_path, f"s{at}", lines, canary.text())
    done = run_budget(tmp_path)
    assert done.returncode == 0 and "turn budget: PASS" in done.stdout, done.stdout


def test_the_tail_of_a_count_is_poisson_and_grows_with_the_dispersion_and_shrinks_with_the_share_of_a_run():
    # Poisson: P(X >= 1) = 1 - exp(-mean), P(X >= 2) = 1 - exp(-mean) (1 + mean).
    assert logs.count_tail(1, 0.12) == pytest.approx(1 - 2.718281828459045**-0.12)
    assert logs.count_tail(2, 0.12) == pytest.approx(1 - 2.718281828459045**-0.12 * 1.12)
    assert logs.count_tail(0, 0.12) == 1.0 and logs.count_tail(3, 0.0) == 0.0
    # A rate that drifts between windows makes a big count likelier at the same mean.
    assert logs.count_tail(4, 2.0, 2.0) > logs.count_tail(4, 2.0, 1.0)
    assert logs.allowed_count(2.0, 0.01, 2.0) > logs.allowed_count(2.0, 0.01, 1.0)
    # The share of a run is divided among its kinds: a run of sixteen once kinds allows each of them no fewer slow turns than one.
    assert logs.allowed_count(0.3, 0.02 / 16) >= logs.allowed_count(0.3, 0.02)
    assert logs.allowed_count(0.0, 0.01) == 0.0
    # A kind spread thinly over sessions has the dispersion of a Poisson count; one session's own expectation has more.
    assert logs.dispersion_of(1.0, 33 * (1.0 / 33) ** 2) == pytest.approx(1.0 + logs.STALL_RATE_VARIANCE / 33)
    assert logs.dispersion_of(5.0, 25.0) == pytest.approx(1.0 + 5 * logs.STALL_RATE_VARIANCE)
    assert logs.dispersion_of(0.0, 0.0) == 1.0


def test_a_canary_that_could_not_map_its_memory_is_noisy_and_the_session_is_not_judged():
    text = canary_text(500, 10) + "canary mmap failed\n"
    canary = Canary.parse(text)
    assert canary.failed and canary.noisy and Canary.parse(canary.text()).failed
    assert Canary.pooled([QUIET, canary]).failed and not Canary.pooled([QUIET]).failed
    verdict = judge_turns(log_of([slow_turn(70_000)], 4000), canary)
    assert verdict.inconclusive and "INCONCLUSIVE" in verdict.report
