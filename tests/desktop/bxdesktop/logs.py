"""What counts as an error in the logs of an isolated session.

The compositor, the shell, the helper scripts and the services all log to
files. `scan_logs` reads them and sorts every line that looks wrong into one of
three classes:

* `error`: a line that matches a FAILING pattern and no rule below. A test that
  calls `LogReport.assert_clean()` fails on it.
* `allowed`: matches a FAILING pattern and an ALLOWED rule. The rule states why
  the line is expected in this sandbox (no GPU, no PipeWire, no parent
  display). Allowed lines are counted and listed in the report, never dropped.
* `known`: matches a KNOWN_DEFECTS rule: a real defect in the code under test
  that is already understood. It does not fail the run, so the suite can be
  green while the defect is open, but every run lists it. Remove the entry
  when the defect is fixed: an entry that stops matching is reported as stale.

Two kinds of line fail a run with no pattern of their own.

A `shell: slow callback` line of the shell host whose `asleep_us` passes ASLEEP_LIMIT_US. Every native plugin's callbacks run on the
compositor's one plugin thread, so a callback that sleeps (on a lock, a join, a child, the bus or the disk) holds every plugin,
whatever the load of the machine: the host times its CPU time and its time in the run queue apart from the rest
(`bingux_shell_host::timing::Meter`), and only the rest counts. A stretch of the rest in which the thread gave up its CPU of its
own accord at most MACHINE_SWITCHES times and read no page from the disk (`major_faults=0`) is no wait of the code: the host of a
virtual machine took the time from the thread, and the line does not fail the run (`asleep_finding` says why the limit is 2 and
not 0). The same goes for a line whose watchdog fields (`watch_looks`, `slept_in`) show the watchdog found the thread asleep for
under half of ASLEEP_LIMIT_US.

A `shell: slow turn` or `shell: slow write` line that `judge_sessions` does not excuse. A turn's CPU time is not inflated by load,
but on an oversubscribed virtual machine the host takes a running thread's virtual CPU away for tens of milliseconds and the guest
charges that time to the thread's CPU clock. Such a stall hits turns at random, at a rate that the stall canary measures on the
same machine in the same minutes (`tests/lib/stall-canary.c`, started with each session); a defect hits the same kind of turn
again and again. `judge_sessions` fails a kind of turn (a plugin and the part of the turn the time went to; a first picture and an
entry are kinds of their own) that is slow more often than that rate explains, a kind or a plugin that is slow in most of its turns,
and a turn too long for any stall the canary saw. On an idle machine (`BINGUX_BUDGET_GATE=1`) it fails any turn over the budget.

The compositor's own error for a callback that held the plugin thread for over 2 s (`ran past its 2s budget`, a strike) is allowed
when the `slow callback` line of that same callback, a few lines on, is no finding by the rules above: the callback spent its time on
a CPU or in the run queue, and a loaded machine struck it, not the plugin.

A rule is a regular expression and a reason. There is no blanket "ignore
warnings" and no rule without a reason; add the narrowest pattern that works.
"""

from __future__ import annotations

import math
import os
import re
from collections.abc import Iterable
from dataclasses import dataclass, field
from pathlib import Path

# A line is a candidate when it matches one of these.
FAILING = [
    re.compile(p)
    for p in (
        r"-CRITICAL\b",
        r"-ERROR\b",
        r"^\s*(FATAL|ERROR)\b",  # Quickshell's own log levels
        r"\bSIGSEGV\b|Segmentation fault|core dumped|Aborted \(core",
        r"\bassertion .* failed\b|\bAssertion `",
        r"ReferenceError|TypeError|SyntaxError|is not a function|is not defined",
        r"Unable to assign|Cannot assign|is not installed|Failed to load|Type .* unavailable",
        r"Lua error|lua:.*error|stack traceback",
        r"Traceback \(most recent call last\)",
        r"panicked at",
        r"\bWARN scene:.*(Error|failed)",
    )
]

ALLOWED = [
    (
        re.compile(r"Gtk-WARNING.*Failed to open display"),
        "mutter-devkit, Mutter's preview window, finds no parent Wayland display; the session runs without it",
    ),
    (
        re.compile(r"Devkit viewer exited; keeping the compositor session alive"),
        "GNOBLIN_DEVKIT_KEEP_SESSION=1 is how the session runs without the preview window",
    ),
    (
        re.compile(r"Failed to connect to colord daemon"),
        "no colord in the sandbox",
    ),
    (
        re.compile(r"quickshell\.service\.pipewire.*Failed to connect pipewire context"),
        "no PipeWire in the sandbox; audio is not covered (docs/desktop-testing.md)",
    ),
    (
        re.compile(r"Read of .*(extensions|switcher)\.json failed: File does not exist"),
        "a new profile has no saved extensions or switcher settings",
    ),
    (
        re.compile(r"xdg-desktop-portal.*(RealtimeKit|PipeWire|fuse|document portal)", re.I),
        "no RealtimeKit, PipeWire or FUSE in the sandbox",
    ),
]

# A callback of a shell plugin that sleeps this long (in microseconds) fails the run (see the module's text).
ASLEEP_LIMIT_US = 100_000

ASLEEP = re.compile(r"shell: slow callback\b.*?\basleep_us=(\d+)")
BLOCKED = re.compile(r"\b(voluntary_switches|major_faults)=(\d+)")
WATCHED = re.compile(r"\bwatch_looks=(\d+) watch_gap_ms=(\d+)")
WALL = re.compile(r"\bwall_us=(\d+)")
# The longest the watchdog may go without a look for its count to clear a callback: a wait of half the limit cannot fall between two
# looks, so a callback it saw asleep for less than half the limit did not wait that long.
WATCH_GAP_LIMIT_MS = ASLEEP_LIMIT_US // 1000 // 4
SLEPT_IN = re.compile(r"\bslept_in=\[([^\]]*)\] sample_ms=(\d+)")
# The most voluntary switches a callback may have had for its asleep time to be put down to the machine (see `asleep_finding`).
MACHINE_SWITCHES = 2
# The compositor's strike on a plugin callback that ran past its budget, and the host's line for that callback when it ended.
STRIKE = re.compile(
    r"the plugin (?P<plugin>\S+): the callback \S+ of generation (?P<generation>\d+) ran past its 2s budget"
)
SLOW_CALLBACK = re.compile(
    r"shell: slow callback\b.*?\bwall_us=(?P<wall>\d+)\b.*\bgeneration=(?P<generation>\d+) plugin=\"(?P<plugin>[^\"]+)\""
)
STRIKE_LIMIT_US = 2_000_000
CPU_US = re.compile(r"\bcpu_us=(\d+)\b")
RUNNABLE_WAIT_US = re.compile(r"\brunnable_wait_us=(\d+)\b")
# How many lines after a strike the line of the callback it struck can be: the compositor's own lines and the host's turn line come between.
STRIKE_LOOKAHEAD = 40
# The field a turn line carries in place of `runnable_wait_us`, `voluntary_switches` and `forced_switches` when the host could not read
# the thread's scheduler figures (`bingux_shell_host::timing::UNMEASURED_FIELD`).
UNMEASURED_FIELD = "scheduler_unmeasured"

KNOWN_DEFECTS: list[tuple[re.Pattern, str]] = [
    (
        re.compile(r"TerminalSidebar\.qml\[973:-1\]: ReferenceError: sidebarCustomise is not defined"),
        "shell/bingux/TerminalSidebar.qml: contentMenu.popupWidth reads `sidebarCustomise`, an id that no longer exists "
        "(found by the first isolated boot, 2026-10-31); the menu falls back to its 272 px minimum width",
    ),
    (
        re.compile(
            r"libmutter-CRITICAL.*meta_gnoblin_window_effects_set_window_outline: "
            r"assertion 'CLUTTER_IS_ACTOR\(parent\)' failed"
        ),
        "Gnoblin (not Bingux): closing a window with `gnoblinctl window close` logs this critical once "
        "(session/test_dock.py::test_the_icon_goes_when_the_last_window_closes, 2026-10-31)",
    ),
]

# ---- the turn judge --------------------------------------------------------------------------------------------------------------

# The turn budget of the shell host, in microseconds (`bingux_shell_host::timing::BUDGET`): the stall canary calls a burst a stall when
# it is charged more.
TURN_BUDGET_US = 5000

# FALSE-FAIL TARGET. A defect-free run on a loaded machine fails the judge's statistical rules in at most RUN_FALSE_FAIL_TARGET (5%) of
# runs. Each rule that counts stalls below gets a share of that target, and its threshold is derived from the share (the arithmetic is
# in `docs/desktop-testing.md`, "The false-fail target"): once kinds ONCE_RUN_ALPHA and turns over BIG_TURN_US BIG_TURN_RUN_ALPHA; the
# rule of the other kinds (`expected + 3 sqrt + 2`, hot-kind cap) fails a Poisson count in 8e-5 of
# runs at 1 expected stall, 8e-4 at 20 and 1.3e-3 at 200, for each kind, about 10 kinds a run: about 1%. It takes no account of
# over-dispersion, which makes it fail more, and it is left as it is. 0.02 + 0.01 + 0.01 = 4%, under the target.
RUN_FALSE_FAIL_TARGET = 0.05
ONCE_RUN_ALPHA = 0.02
BIG_TURN_RUN_ALPHA = 0.01
# Stalls are over-dispersed: the canary's windows of 1, 10 and 30 s had 1.3, 2.4 and 4.2 times a Poisson count's variance (4.7% of 2 ms
# bursts on average, 2.6 to 6.9% in windows of 60 s). A rate that drifts between windows is a gamma mixture of Poisson counts whose
# variance is `mean + STALL_RATE_VARIANCE * mean^2` for the counts of one session; the variance in excess of the mean fits 0.09 to 0.25 of
# the squared count (1.4 stalls at 12 in a 10 s window, 3.2 at 37 in 30 s, 0.3 at 1.2 in 1 s) and 0.12 is the 10 s figure, the length of the
# stretch in which a session's first pictures and entries happen. A kind's dispersion is 1 + STALL_RATE_VARIANCE * (sum of each session's
# expected squared) / (sum of each session's expected): 1 for kinds spread thinly over many sessions, more for one session's own.
STALL_RATE_VARIANCE = 0.12
# A turn charged over this is more than one ordinary stall (60 to 80 ms in most, over 100 ms in 3.5% of the stalls of a load of 90: a
# thread that loses its virtual CPU twice in a row). The turns over it are a family of their own: their number is judged against the
# stalls this big that the canary saw (BIG_TURN_RUN_ALPHA), instead of one fixed size that a run's many turns will sooner or later pass.
BIG_TURN_US = 100_000
# One turn over this fails on its own: the largest stall seen in 27,000 bursts was 303 ms, and this is over three times that (a canary
# that saw larger moves it to twice the largest).
SINGLE_TURN_CEILING_US = 1_000_000
# A kind with fewer timed turns than this has no majority to speak of: two of three is chance in a run of many such kinds (about 15 of them,
# at 0.3 to 0.9% for each, were 5% of runs), so the share of its slow turns says nothing and only its allowance (`expected + 3 sqrt + 2`)
# judges it. A defect that repeats on a small kind is seen by the run, which pools the kind over its sessions.
SMALL_KIND_TURNS = 10
# A kind of turn fails when its slow turns pass the stalls the canary's rate expects for it by this many standard deviations and a
# fixed slack: a Poisson count a few deviations over its mean is not chance, and the slack keeps a count of one or two (a kind that
# has little time at risk) from failing on a single unlucky stall.
ALLOWANCE_DEVIATIONS = 3
ALLOWANCE_SLACK = 2
# A stall hits a turn the more often the longer it runs, at a power of its length that the canary measures with bursts of two lengths
# (`Canary.short_work_us`; `measured_exponent`). On the build machine the power was 1.0 at a load of 90 (bursts of 0.5 ms hit in 1.09% of
# 33,186 and bursts of 2 ms in 4.73% of 31,851, in the same 20 minutes: 4.3 times less for a quarter of the work), and 1.2 to 1.6 in
# three runs at a load of 2 to 4 (a few stalls each). HAZARD_EXPONENT is the power with no measurement, and the largest the judge uses:
# the turns of a run at a load of 2 to 4 (39,000 of them, 16 s of CPU time) were hit as often as 1.5 says (168 stalls expected, about 164
# seen apart from the repeating slow turns) and not as often as a rate for each millisecond says (311). At a load of 90, 1.0 says it:
# the dock's renders and ticks of one run were slow 75 and 95 times, 1.0 expected 75 and 86 and 1.5 expected 47 and 55.
HAZARD_EXPONENT = 1.5
# The smallest power the judge uses, and the least stalls of each length that the canary of a run must have seen for the judge to
# measure the power rather than assume HAZARD_EXPONENT.
HAZARD_EXPONENT_MIN = 1.0
EXPONENT_MIN_STALLS = 30
# One-sided 95% normal quantile, for the upper bound of the canary's stall rate.
Z_95 = 1.645
# A slow turn whose line also shows it asleep (on neither a CPU nor the run queue) is not a stall's: a stall that is charged to the CPU
# clock leaves no sleep (7,416 bursts of a canary that never blocks, 369 of them stalls, were asleep for 0.7 ms at most). Only a thread
# that blocked can be asleep, and the machine wakes a thread late: a turn that blocks for 1 ms was asleep over 50 ms in 1.18% of 7,384
# turns (87, every one with a single voluntary switch) and over 100 ms in one (0.01%), never over 200 ms. So a turn asleep for more than
# the limit of a slow callback fails on its own, and one asleep for more than STALL_ASLEEP_LIMIT_US with more than MACHINE_SWITCHES
# voluntary switches (the rule of a slow callback) does too; one asleep for less than the limit with at most that many switches is a
# slow turn like any other, judged by how often its kind repeats.
STALL_ASLEEP_LIMIT_US = ASLEEP_LIMIT_US // 2
# The most turns of a kind a report prints, and the turns it prints for a failing kind.
REPORT_KINDS = 12
REPORT_TURNS = 3
# A turn that is the first picture of a node, and the entry of a plugin, happen once for each node and plugin of a session: such a turn
# has no fast siblings to excuse it, so it is a kind of its own, and its exposure is its own (a turn of the steady state is never
# credited to it).
ONCE_PARTS = ("first", "entry")
# What the stalls may excuse of a once kind (a first picture, an entry): as many slow turns as the stalls alone give in more than a
# share of runs, ONCE_RUN_ALPHA divided among the run's once kinds (a run has about 16: a first picture and an entry for each plugin), at
# the kind's over-dispersed tail (`allowed_count`). `expected + 3 sqrt(expected) - 1` allowed no slow turn under an expectation of 0.31
# stalls, and a stall gives one slow turn in 1 - exp(-expected) of runs, up to 27%: a run of the 18 OSD sessions at a load of 70 failed
# on one first picture of the wallpaper (70.8 ms of CPU, against 5.9 ms for the same picture in another session), and over its 2 once
# kinds the rule failed 19 defect-free runs in 100. A kind that is slow again and again fails as before.
# What the machine's stalls may excuse of a hot kind (one with at least HOT_TURNS timed turns): the canary's rate at its 95% upper bound
# is up to twice the rate it measured when a session is short (100 bursts of one canary of 60 s: 2.4 times at 3%, with 650 bursts 1.4
# times), and a hot kind multiplies that excess by thousands of turns, so a rate that rests on few bursts is read at no more than
# HOT_RATE_BOUND times the measured rate once the canary has seen HOT_MIN_STALLS stalls, and before
# that a hot kind may have no more than EXCUSE_SHARE of its timed turns and the slack: a loaded machine must not excuse a regression of
# 3% of a kind that has thousands of turns. The 25 s sessions of the 650-burst canary read at 1.35 times their rate and are not capped.
# A kind of few turns is not capped: a stall that lands outside every measured part of a turn is charged to `other`, whose few long
# turns are hit often.
EXCUSE_SHARE = 0.02
HOT_RATE_BOUND = 1.5
HOT_MIN_STALLS = 10
HOT_TURNS = 1000
# A kind that is slow in more than this share of its timed turns, and at least twice, fails whatever its allowance: a plugin that is slow
# on most turns of a kind is not unlucky, and a kind with so few turns that the slack of 2 would pass it is still judged. So does a plugin
# that is slow in more than this share of all its timed turns, and at least three times, however its slow turns divide among its kinds.
MAJORITY_SHARE = 0.5
MAJORITY_MIN = 2
PLUGIN_MAJORITY_MIN = 3
# A canary that saw stalls in more than this share of its bursts (of at least NOISY_MIN_BURSTS of them) measured a machine on which
# no verdict on 5 ms turns means anything: the session is inconclusive (a skip, never a pass), and its turns are left out.
NOISY_RATE = 0.25
NOISY_MIN_BURSTS = 20
# On an idle machine (`BINGUX_BUDGET_GATE=1`, or `strict=True`) any turn over the budget fails: nothing may excuse it.
STRICT_ENV = "BINGUX_BUDGET_GATE"

# The host's warnings for a turn or a picture write over its budget.
SLOW_LINE = re.compile(r"shell: slow (turn|write)\b")
# Every other record of one turn of the plugin thread: the host's `shell-turn` (a turn that painted or took 0.3 ms) and `shell-entry`
# lines (BINGUX_SHELL_TIMING=1), and the turn lines of a plugin that times its own callbacks (`window-frames-turn`).
TIMED_LINE = re.compile(r"\bshell-turn |\bshell-entry |\bwindow-frames-turn ")
FIELD = re.compile(r"\b(\w+)=(\d+)\b")
# The plugin a line names: `plugin="bingux-dock"` where the compositor adds the field (and `plugin=dock` of a `shell-entry` line), else
# the text of the entry's own warning.
PLUGIN = re.compile(r'\bplugin="?([\w-]+)|\bentry of ([\w-]+):')
# The name of a turn that a plugin times itself (`window-frames turn=sync`), and the entry of a plugin.
TURN_NAME = re.compile(r"\bturn=([\w-]+)")
ENTRY = re.compile(r"\bshell-entry |\bentry of ")
# Where the host spends a turn, apart from the picture write: each is a stretch of the turn's wall time (`bingux_shell_host::timing`).
PARTS = ("render", "events", "reconcile", "deadlines", "requests", "tick", "other")


def plugin_of(line: str) -> str:
    """The plugin a log line is about, without the `bingux-` that the compositor puts before its name."""
    found = PLUGIN.search(line)
    name = next((group for group in found.groups() if group), "?") if found else "?"
    return name.removeprefix("bingux-")


def parts_of(line: str, fields: dict[str, int]) -> dict[str, float]:
    """Where the CPU time of one timed turn went, in microseconds by part: a stall lands in a part of a turn in proportion to the time
    the part takes, so this is the time each part has at risk. A picture write is a part of its own (`write`, its CPU time); the rest
    are the host's phases of the turn (`PARTS`), which the line gives in wall time and which are scaled to the turn's CPU time. A turn
    that names itself (a plugin's `turn=sync`, or the entry of a plugin) is one part, and so is one that gave a node its first picture
    (`first_paints`: the host counts them), apart from its writes."""
    cpu = float(fields.get("cpu_us", 0))
    if ENTRY.search(line):
        return {"entry": cpu}
    named = TURN_NAME.search(line)
    if named:
        return {named.group(1): cpu}
    wall = fields.get("total_us", 0)
    write = float(fields.get("write_cpu_us", 0))
    if fields.get("first_paints", 0) > 0:
        # A turn that gave a node its first picture is one kind of turn whatever else it did: it happens once for each node.
        return {part: us for part, us in {"first": max(0.0, cpu - write), "write": write}.items() if us > 0}
    scale = min(1.0, cpu / wall) if wall else 1.0
    parts = {part: fields.get(f"{part}_us", 0) * scale for part in PARTS}
    parts["write"] = write
    return {part: us for part, us in parts.items() if us > 0}


# The fields of a turn line that the judge reads (the rest, a dozen timings of the host's passes, only help a person).
KEPT_FIELDS = (
    "total_us",
    "cpu_us",
    "write_cpu_us",
    "runnable_wait_us",
    "voluntary_switches",
    "forced_switches",
    "first_paints",
    UNMEASURED_FIELD,
    *(f"{p}_us" for p in PARTS),
)
FIRST_TIMING = re.compile(r"\b\w+_us=")
PLUGIN_FIELD = re.compile(r'\bplugin="?[\w-]+"?')


def trimmed(line: str) -> str:
    """A turn line cut down to what `SlowTurn.read` and `parts_of` read of it: its text up to the first timing, those timings, and the
    plugin field the compositor adds. `TurnLog.summary` keeps lines like this."""
    first = FIRST_TIMING.search(line)
    if not first:
        return line.strip()
    kept = [f"{name}={value}" for name, value in FIELD.findall(line) if name in KEPT_FIELDS]
    plugin = PLUGIN_FIELD.search(line[first.start() :])
    return " ".join([line[: first.start()].rstrip(), *kept, *([plugin.group(0)] if plugin else [])])


@dataclass(frozen=True)
class SlowTurn:
    """One `slow turn` or `slow write` line, read."""

    kind: str  # "turn" or "write"
    plugin: str
    part: str  # where the turn spent its time: the longest of its parts (a stall is longer than all the others), or `write`
    charged_us: int  # the CPU time the budget is judged on: a turn's apart from its picture writes, or a write's
    asleep_us: int | None  # wall time on neither a CPU nor the run queue; None when the line does not say
    voluntary: (
        int | None
    )  # the times the thread gave up its CPU of its own accord in the turn; None when the line does not say
    line: str
    unmeasured: bool = False  # the host could not read the thread's scheduler figures: no run-queue wait, no switches

    @classmethod
    def read(cls, line: str) -> SlowTurn:
        fields = {name: int(value) for name, value in FIELD.findall(line)}
        kind = SLOW_LINE.search(line).group(1)
        cpu = fields.get("cpu_us", 0)
        charged = fields.get("write_cpu_us", 0) if kind == "write" else cpu - fields.get("write_cpu_us", 0)
        asleep = None
        if {"total_us", "cpu_us", "runnable_wait_us"} <= fields.keys():
            asleep = max(0, fields["total_us"] - cpu - fields["runnable_wait_us"])
        parts = {} if kind == "write" else parts_of(line, fields)
        parts.pop("write", None)
        part = "write" if kind == "write" else max(parts, key=parts.get) if parts else "other"
        return cls(
            kind,
            plugin_of(line),
            part,
            charged,
            asleep,
            fields.get("voluntary_switches"),
            line,
            fields.get(UNMEASURED_FIELD) == 1,
        )

    @property
    def label(self) -> str:
        """The kind of turn: the plugin and the part of the turn that took the time."""
        return f"{self.plugin}/{self.part}"

    def __str__(self) -> str:
        return f"{self.label} slow {self.kind}, {self.charged_us / 1000:.1f} ms of cpu: {self.line.strip()[:400]}"


@dataclass
class TurnLog:
    """What a log says of the plugin thread's turns: those timed, by kind, how exposed each kind is to a stall, and the turns over
    budget.

    A turn's kind is the plugin and the part of the turn the time went to (`render`, `events`, `requests`, the entry of the plugin, a
    plugin's own `sync`, a picture `write`). A stall lands on a part in proportion to the CPU time the part takes, and a turn is hit
    the more often the longer it runs (`HAZARD_EXPONENT`), so a timed turn adds `(cpu time in ms) ** HAZARD_EXPONENT`, shared among the
    parts of the turn by their time, to `risk[kind]`, and its CPU time in ms, shared the same way, to `linear[kind]` (the exposure at the
    least power the judge uses, for a canary that measured a power under HAZARD_EXPONENT). A slow turn adds none: the CPU time it was
    charged holds the stall."""

    timed: int = 0
    slow: list[SlowTurn] = field(default_factory=list)
    turns: dict[str, int] = field(default_factory=dict)  # timed turns by kind
    cpu_us: dict[str, float] = field(default_factory=dict)  # their CPU time by kind, for the report
    risk: dict[str, float] = field(default_factory=dict)  # their exposure to a stall by kind
    linear: dict[str, float] = field(
        default_factory=dict
    )  # their CPU time in ms by kind, as if a stall hit in proportion to it

    def add(self, line: str) -> None:
        if SLOW_LINE.search(line):
            turn = SlowTurn.read(line)
            self.slow.append(turn)
            self.timed += 1
            self.turns[turn.label] = self.turns.get(turn.label, 0) + 1
        elif TIMED_LINE.search(line):
            fields = {name: int(value) for name, value in FIELD.findall(line)}
            plugin = plugin_of(line)
            parts = parts_of(line, fields)
            total = sum(parts.values())
            cpu_ms = fields.get("cpu_us", 0) / 1000
            hazard = cpu_ms**HAZARD_EXPONENT
            for part, us in parts.items():
                kind = f"{plugin}/{part}"
                self.cpu_us[kind] = self.cpu_us.get(kind, 0.0) + us
                share = us / total if total else 1.0
                self.risk[kind] = self.risk.get(kind, 0.0) + hazard * share
                self.linear[kind] = self.linear.get(kind, 0.0) + cpu_ms * share
            # The turn is counted under the part that took most of it (without the picture write, which the host judges apart).
            turn_parts = {part: us for part, us in parts.items() if part != "write"}
            part = max(turn_parts, key=turn_parts.get) if turn_parts else "other"
            self.turns[f"{plugin}/{part}"] = self.turns.get(f"{plugin}/{part}", 0) + 1
            if "write" in parts:
                self.turns[f"{plugin}/write"] = self.turns.get(f"{plugin}/write", 0) + 1
            self.timed += 1

    @classmethod
    def from_lines(cls, lines: Iterable[str]) -> TurnLog:
        log = cls()
        for line in lines:
            log.add(line)
        return log

    def summary(self) -> dict:
        """What the judge reads of this log, as plain data: the slow lines as logged, and the timed turns reduced to their count and, by
        kind, their count, CPU time and exposure (`from_summary` makes the log again). It is the trimmed copy of a run's logs that a
        test can keep (`tests/desktop/fast/fixtures`): a run times tens of thousands of turns, and the judge uses only their sums."""
        return {
            "timed": self.timed,
            "turns": dict(sorted(self.turns.items())),
            "cpu_us": {kind: round(us) for kind, us in sorted(self.cpu_us.items())},
            "risk": {kind: round(value, 3) for kind, value in sorted(self.risk.items())},
            "risk_linear": {kind: round(value, 3) for kind, value in sorted(self.linear.items())},
            "slow": [trimmed(turn.line) for turn in self.slow],
        }

    @classmethod
    def from_summary(cls, data: dict) -> TurnLog:
        return cls(
            data["timed"],
            [SlowTurn.read(line) for line in data["slow"]],
            dict(data["turns"]),
            {kind: float(us) for kind, us in data["cpu_us"].items()},
            {kind: float(value) for kind, value in data["risk"].items()},
            {kind: float(value) for kind, value in data.get("risk_linear", {}).items()},
        )

    @classmethod
    def pooled(cls, logs: Iterable[TurnLog]) -> TurnLog:
        """The logs of several sessions as one: a defect that repeats in each of them is seen by its sum."""
        total = cls()
        for log in logs:
            total.timed += log.timed
            total.slow.extend(log.slow)
            for mine, theirs in (
                (total.turns, log.turns),
                (total.cpu_us, log.cpu_us),
                (total.risk, log.risk),
                (total.linear, log.linear),
            ):
                for kind, value in theirs.items():
                    mine[kind] = mine.get(kind, 0) + value
        return total


def run_summary(sessions: Iterable[tuple[TurnLog, Canary]]) -> dict:
    """What the judge reads of a run, session by session, as plain data (`TurnLog.summary` and the canary's lines of each):
    `sessions_of_summary` makes the sessions again. It is the trimmed copy of a run's logs that a test keeps (`fast/fixtures`)."""
    return {"sessions": [{"canary": canary.text(), **turns.summary()} for turns, canary in sessions]}


def sessions_of_summary(data: dict) -> list[tuple[TurnLog, Canary]]:
    """The sessions of a `run_summary`, or of the single pooled session that a summary of the first judge held."""
    parts = data["sessions"] if "sessions" in data else [data]
    return [(TurnLog.from_summary(part), Canary.parse(part["canary"])) for part in parts]


@dataclass(frozen=True)
class Canary:
    """What the stall canary (`tests/lib/stall-canary.c`) measured: the bursts it ran and how much CPU time each stall was charged.

    The canary does a fixed amount of work and sleeps, and logs each burst that is charged over the turn budget. The work is the
    same every time, so a burst that is charged more has the machine's stall in it and nothing else. Some of its threads run shorter
    bursts, to measure how fast the rate falls with the length (`measured_exponent`): `bursts`, `work_us` and `charged_us` are the long
    bursts', the `short_` fields the others'."""

    bursts: int = 0
    work_us: int = 0
    charged_us: tuple[int, ...] = ()  # the CPU time of each burst that was charged over the budget
    short_bursts: int = 0
    short_work_us: int = 0
    short_charged_us: tuple[int, ...] = ()
    failed: bool = False  # the canary could not map its memory (`canary mmap failed`): its bursts were short and its rate is too low

    @property
    def short_stalls(self) -> int:
        return len(self.short_charged_us)

    @property
    def short_rate(self) -> float:
        return self.short_stalls / self.short_bursts if self.short_bursts else 0.0

    @property
    def stalls(self) -> int:
        return len(self.charged_us)

    @property
    def rate(self) -> float:
        return self.stalls / self.bursts if self.bursts else 0.0

    @property
    def rate_upper(self) -> float:
        """The upper bound of the stall rate of one burst at 95% confidence (Wilson). A short session has few bursts, and a rate read
        off a handful of them says little. 0 when the canary ran no burst: with no measurement there is nothing to be lenient for."""
        n = self.bursts
        if not n:
            return 0.0
        p = self.rate
        centre = p + Z_95 * Z_95 / (2 * n)
        spread = Z_95 * math.sqrt(p * (1 - p) / n + Z_95 * Z_95 / (4 * n * n))
        return min(1.0, (centre + spread) / (1 + Z_95 * Z_95 / n))

    def expected_stalls(
        self, risk: float, linear: float | None = None, exponent: float = HAZARD_EXPONENT, rate: float | None = None
    ) -> float:
        """The stalls this machine's rate expects for a kind whose timed turns have `risk` (`TurnLog`), at the rate's 95% upper bound
        (or at `rate`). The canary's burst is `work_us` long and was hit at `rate_upper`: a turn of the same length is hit as often, and
        a turn of another length `exponent` powers of the ratio as often. `exponent` is HAZARD_EXPONENT with no measurement, and when
        the canary measured a smaller one (`measured_exponent`) the exposure is read between `linear`, the kind's CPU time (power 1),
        and `risk` (power HAZARD_EXPONENT), by the measured power."""
        if not self.work_us:
            return 0.0
        rate = self.rate_upper if rate is None else rate
        work_ms = self.work_us / 1000
        if linear is None or exponent >= HAZARD_EXPONENT:
            return rate * risk / work_ms**HAZARD_EXPONENT
        share = (exponent - HAZARD_EXPONENT_MIN) / (HAZARD_EXPONENT - HAZARD_EXPONENT_MIN)
        return rate * ((1 - share) * linear / work_ms + share * risk / work_ms**HAZARD_EXPONENT)

    @property
    def noisy(self) -> bool:
        """The canary saw stalls in more than NOISY_RATE of its bursts: the machine took the CPU from the thread too often for a turn
        over 5 ms to say anything about the code. (A canary of fewer than NOISY_MIN_BURSTS bursts is too short to say.)"""
        return self.failed or (self.bursts >= NOISY_MIN_BURSTS and self.rate > NOISY_RATE)

    def share_over_upper(self, over_us: int) -> float:
        """The share of this canary's stalls charged over `over_us`, at its 95% upper bound (Wilson). 1 with no stall to go by: no data
        excuses nothing for a turn this big only when no turn can be expected (the expectation is 0 with no canary)."""
        n = self.stalls
        if not n:
            return 1.0
        p = sum(1 for us in self.charged_us if us > over_us) / n
        centre = p + Z_95 * Z_95 / (2 * n)
        spread = Z_95 * math.sqrt(p * (1 - p) / n + Z_95 * Z_95 / (4 * n * n))
        return min(1.0, (centre + spread) / (1 + Z_95 * Z_95 / n))

    @property
    def largest_us(self) -> int:
        return max(self.charged_us, default=0)

    @property
    def single_turn_limit_us(self) -> int:
        """The CPU time over which one turn fails alone: SINGLE_TURN_CEILING_US, or twice the canary's largest stall if that is more."""
        return max(SINGLE_TURN_CEILING_US, 2 * self.largest_us)

    def describe(self) -> str:
        if not self.bursts:
            return "no canary ran (the allowance of a kind of turn is its 2 slow turns of slack)"
        text = (
            f"{self.bursts} bursts of {self.work_us / 1000:g} ms, {self.stalls} charged over the budget "
            f"({self.rate:.1%}, at most {self.rate_upper:.1%} at 95%)"
        )
        if self.charged_us:
            ordered = sorted(self.charged_us)
            text += f"; a stall charged {ordered[0] / 1000:.0f} to {ordered[-1] / 1000:.0f} ms (median {ordered[len(ordered) // 2] / 1000:.0f})"
        return text

    def text(self) -> str:
        """The canary's lines that `parse` reads this canary back from (the stalls at their burst numbers are not kept)."""
        short = f" short_us={self.short_work_us}" if self.short_work_us else ""
        lines = [f"canary start work_us={self.work_us} sleep_us=0{short}"]
        lines += [f"canary stall n={at + 1} at_ms=0 cpu_us={us} wall_us=0" for at, us in enumerate(self.charged_us)]
        lines += [
            f"canary stall n={at + 1} at_ms=0 cpu_us={us} wall_us=0 work_us={self.short_work_us} short={self.short_bursts}"
            for at, us in enumerate(self.short_charged_us)
        ]
        lines.append(f"canary bursts n={self.bursts + self.short_bursts} at_ms=0 short={self.short_bursts}")
        if self.failed:
            lines.append("canary mmap failed")
        return "\n".join(lines) + "\n"

    @classmethod
    def parse(cls, text: str) -> Canary:
        """The canary in its log. `n` of a line counts the bursts of every thread, `short` those of the short ones so far, and a stall
        line of a short burst says `work_us` of its own, under the long burst's."""
        total, short_total, work, short_work, charged, short_charged = 0, 0, 0, 0, [], []
        failed = False
        for line in text.splitlines():
            if not line.startswith("canary "):
                continue
            if line.startswith("canary mmap failed"):
                failed = True
                continue
            fields = {name: int(value) for name, value in FIELD.findall(line)}
            if line.startswith("canary start"):
                work, short_work = fields.get("work_us", 0), fields.get("short_us", 0)
                continue
            if "n" not in fields:
                continue
            total = max(total, fields["n"])
            short_total = max(short_total, fields.get("short", 0))
            if line.startswith("canary stall") and "cpu_us" in fields:
                if short_work and fields.get("work_us", work) == short_work != work:
                    short_charged.append(fields["cpu_us"])
                else:
                    charged.append(fields["cpu_us"])
        short_work = short_work if short_total else 0
        return cls(total - short_total, work, tuple(charged), short_total, short_work, tuple(short_charged), failed)

    @classmethod
    def read(cls, path: Path) -> Canary:
        try:
            return cls.parse(path.read_text(errors="replace"))
        except OSError:
            return cls()

    @classmethod
    def pooled(cls, canaries: Iterable[Canary]) -> Canary:
        """The canaries of several sessions of one run as one: the machine's stall rate does not change with the session."""
        canaries = [canary for canary in canaries if canary.bursts]
        return cls(
            sum(c.bursts for c in canaries),
            next((c.work_us for c in canaries if c.work_us), 0),
            tuple(value for c in canaries for value in c.charged_us),
            sum(c.short_bursts for c in canaries),
            next((c.short_work_us for c in canaries if c.short_work_us), 0),
            tuple(value for c in canaries for value in c.short_charged_us),
            any(c.failed for c in canaries),
        )


def measured_exponent(canaries: Iterable[Canary]) -> float:
    """The power of its length at which a stall hits a turn on this machine in these minutes, from bursts of two lengths: the log of
    the ratio of their rates over the log of the ratio of their lengths, taken at its upper 95% bound (a count of stalls has a spread)
    and kept between HAZARD_EXPONENT_MIN and HAZARD_EXPONENT. The canaries are those of a run, pooled: one session has a handful of
    stalls of the short bursts, a run enough of them; with fewer than EXPONENT_MIN_STALLS of either length the power is HAZARD_EXPONENT,
    which is never more lenient."""
    pooled = Canary.pooled(canaries)
    if (
        min(pooled.stalls, pooled.short_stalls) < EXPONENT_MIN_STALLS
        or not pooled.short_work_us
        or pooled.short_work_us >= pooled.work_us
        or not pooled.short_bursts
    ):
        return HAZARD_EXPONENT
    ratio = math.log(pooled.work_us / pooled.short_work_us)
    power = math.log(pooled.rate / pooled.short_rate) / ratio
    spread = math.sqrt(1 / pooled.stalls + 1 / pooled.short_stalls) / ratio
    return min(HAZARD_EXPONENT, max(HAZARD_EXPONENT_MIN, power + Z_95 * spread))


def strict_from_env() -> bool:
    """Whether the run asked for the strict gate of an idle machine (`BINGUX_BUDGET_GATE=1`)."""
    return os.environ.get(STRICT_ENV) == "1"


@dataclass(frozen=True)
class KindVerdict:
    """What the logs say of one kind of turn: how many were timed, how many were over the budget, and how many the stall rate expects."""

    kind: str
    turns: int  # timed
    slow: tuple[SlowTurn, ...]
    cpu_ms: float  # CPU time of the kind's timed turns
    expected: float  # stalls the canary's rate expects for that time (before the cap on what they may excuse)
    allowed: float
    once: bool = False  # a turn of this kind happens once for each node, plugin or session: its own exposure, no steady-state turn's
    gating: bool = True  # false for a once kind of a single session judged apart from its run: reported, not failed

    @property
    def mostly_slow(self) -> bool:
        """Slow in most of its turns (and at least twice): the allowance does not matter."""
        return (
            self.turns >= SMALL_KIND_TURNS
            and len(self.slow) >= MAJORITY_MIN
            and len(self.slow) > MAJORITY_SHARE * self.turns
        )

    @property
    def ok(self) -> bool:
        return not self.gating or (len(self.slow) <= self.allowed and not self.mostly_slow)

    def __str__(self) -> str:
        mostly = ", slow in most of its turns" if self.mostly_slow else ""
        once = ", once for each node or plugin: the most that stalls alone give" if self.once else ""
        return (
            f"{self.kind}: {self.turns} timed turns ({self.cpu_ms:.0f} ms of cpu), {len(self.slow)} slow, "
            f"{self.expected:.2f} expected from the stall rate, at most {self.allowed:.1f} allowed{once}{mostly}"
        )


@dataclass(frozen=True)
class TurnVerdict:
    ok: bool
    report: str
    kinds: tuple[KindVerdict, ...] = ()  # every kind with a slow turn
    alone: tuple[
        SlowTurn, ...
    ] = ()  # the turns that fail without regard to the rate: too long for any stall, or asleep
    slow: int = 0
    inconclusive: bool = (
        False  # every session's canary saw a machine too noisy to judge: nothing was judged, `ok` is not a pass
    )
    strict: bool = False

    @property
    def failed(self) -> tuple[KindVerdict, ...]:
        """The kinds of turn whose slow turns the stall rate does not explain."""
        return tuple(kind for kind in self.kinds if not kind.ok)

    def assert_ok(self) -> None:
        """Print the report, and raise it when the run fails. An inconclusive verdict skips the test: it is not a pass."""
        print(self.report)
        if self.inconclusive:
            import pytest

            pytest.skip(self.report.splitlines()[-1])
        if not self.ok:
            raise AssertionError(self.report)


def once_kind(label: str) -> bool:
    """Whether a kind of turn happens once for each node or plugin: the first picture of a node, the entry of a plugin (`ONCE_PARTS`)."""
    return label.rpartition("/")[2] in ONCE_PARTS


def count_tail(count: int, mean: float, dispersion: float = 1.0) -> float:
    """The probability that a count of mean `mean` is at least `count`: Poisson, or negative binomial of variance `dispersion * mean`."""
    if count <= 0:
        return 1.0
    if mean <= 0:
        return 0.0
    if dispersion <= 1.0 + 1e-9:
        terms = (math.exp(-mean + at * math.log(mean) - math.lgamma(at + 1)) for at in range(count))
    else:
        size, keep = mean / (dispersion - 1.0), 1.0 / dispersion
        head = size * math.log(keep) - math.lgamma(size)
        terms = (
            math.exp(head + math.lgamma(at + size) - math.lgamma(at + 1) + at * math.log1p(-keep))
            for at in range(count)
        )
    return max(0.0, 1.0 - sum(terms))


def allowed_count(expected: float, tail: float, dispersion: float = 1.0) -> float:
    """The most slow turns that the stalls alone give in more than `tail` of runs, when they expect `expected`: the largest count whose
    tail (at least that many) is over `tail`. 0 when the stalls give even one in under `tail`."""
    most, bound = 0, expected + 12 * math.sqrt(dispersion * expected) + 12
    while most < bound and count_tail(most + 1, expected, dispersion) > tail:
        most += 1
    return float(most)


def dispersion_of(expected: float, expected_squared: float) -> float:
    """The variance of a kind's stall count over its mean: 1 + STALL_RATE_VARIANCE * sum(e^2) / sum(e) over its sessions' expectations."""
    return 1.0 + STALL_RATE_VARIANCE * expected_squared / expected if expected > 0 else 1.0


def turn_is_the_codes(turn: SlowTurn, limit_us: int) -> bool:
    """Whether one slow turn fails on its own, whatever the stall rate: it was charged more than any stall of the machine (`limit_us`),
    it was asleep for more than the limit of a slow callback, or it was asleep for over STALL_ASLEEP_LIMIT_US and gave up its CPU of
    its own accord more than MACHINE_SWITCHES times (or the line does not say how often). A thread that blocked once or twice and
    woke late is the machine's, up to the limit: see STALL_ASLEEP_LIMIT_US."""
    if turn.charged_us > limit_us:
        return True
    if turn.asleep_us is None:
        return False
    if turn.asleep_us > ASLEEP_LIMIT_US:
        return True
    return turn.asleep_us > STALL_ASLEEP_LIMIT_US and (turn.voluntary is None or turn.voluntary > MACHINE_SWITCHES)


def judge_turns(turns: TurnLog, canary: Canary | None, *, strict: bool | None = None, once: bool = True) -> TurnVerdict:
    """The verdict on the turns of one session: `judge_sessions` of it alone."""
    return judge_sessions([(turns, canary)], strict=strict, once=once)


def judge_sessions(
    sessions: Iterable[tuple[TurnLog, Canary | None]],
    *,
    strict: bool | None = None,
    once: bool = True,
    exponent: float | None = None,
) -> TurnVerdict:
    """Judge the turns of one or more sessions against the 5 ms budget on a machine that may take CPU time from a running thread.

    A thread's CPU clock does not run while the thread waits for a CPU, so load does not inflate a turn. A virtual machine whose host
    is busy does: it takes the virtual CPU from a thread that is running and the guest charges the time to that thread, wherever in
    its work the thread happens to be (6 to 70 ms on the build machine, depending on its load). Such a stall hits turns at random, at
    a rate the canary measures on the same machine in the same minutes (`Canary.expected_stalls`); a defect hits the same kind of turn
    again and again. So the turns are judged by repetition for each kind, not by their size. Each session is read with the canary that ran
    beside it and no other: a quiet session is not excused by the stalls of a noisy one before it. The kinds are pooled over the sessions,
    and the stalls expected for a kind are the sum of each session's own (`TurnLog.risk` of the session at its canary's rate).

    1. Turns are grouped by kind, the plugin and the part of the turn the time went to (`SlowTurn.label`). A stall lands on a part in
       proportion to the CPU time the part takes, and a turn is hit more often the longer it runs, so the stalls expected for a kind
       are the canary's rate scaled by the exposure of the kind's timed turns (`TurnLog.risk`, `Canary.expected_stalls`): lambda. The
       first picture of a node and the entry of a plugin are kinds of their own (`ONCE_PARTS`): they happen once for each node or
       plugin, and no turn of the steady state is credited to them.
    2. A kind fails when its slow turns pass lambda + 3 * sqrt(lambda) + 2, with the rate at its 95% upper bound (a canary of few
       bursts says little). A once kind may have as many slow turns as the
       stalls alone give in all but a share of runs: ONCE_RUN_ALPHA divided among the run's once kinds,
       at the kind's over-dispersed tail (`allowed_count`, `dispersion_of`), so that a run with nothing wrong fails on them in at most
       2% of runs (the whole judge: RUN_FALSE_FAIL_TARGET, under 5%), and a first picture that is slow again and again fails. The allowance of a hot kind
       (HOT_TURNS timed turns) is lambda at HOT_RATE_BOUND times the measured rate, never more than the upper bound's, when the canary saw
       HOT_MIN_STALLS stalls, and a share of EXCUSE_SHARE of its timed turns when it did not. A turn of 30 ms that repeats fails that
       way, and so does one that costs a stall's time every time. The power of the turn's length in lambda is the one the canary of the
       run measured with bursts of two lengths, between HAZARD_EXPONENT_MIN and HAZARD_EXPONENT (`measured_exponent`). A session judged
       apart from its run (`shell-budget.py`) is read at the power that the whole run measured (`exponent`): the machine is the same
       and one session has too few stalls of the short bursts to measure it, which left a hot kind at HAZARD_EXPONENT and its 2% share.
    3. A kind of SMALL_KIND_TURNS timed turns or more slow in most of them (more than MAJORITY_SHARE, and
       at least twice) fails whatever its allowance, and so does a plugin
       slow in most of all its timed turns (at least PLUGIN_MAJORITY_MIN of them), however they divide among its kinds.
    4. A turn over SINGLE_TURN_CEILING_US (or twice the canary's largest stall) fails alone: no stall of this machine explains it. So
       does a turn whose line shows it asleep (on neither a CPU nor the run queue) for more than the limit of a slow callback, or for
       half of it with more than MACHINE_SWITCHES voluntary switches (`turn_is_the_codes`): a stall that the guest charges to the CPU
       clock leaves no sleep, and the machine wakes a thread that blocked briefly late by up to about the limit. A turn asleep for less,
       with those switches or fewer, is a slow turn of its kind. The turns over BIG_TURN_US (more than one ordinary stall) are counted as
       a family, against the stalls this big that the canary saw and the run's total expected stalls, at BIG_TURN_RUN_ALPHA. A slow turn
       whose line has no scheduler figures (`UNMEASURED_FIELD`) makes a run with no failure inconclusive.
    5. A session whose canary saw stalls in more than NOISY_RATE of its bursts says nothing about the code: it is left out, and a
       verdict with no session left is inconclusive (a skip: `assert_ok`).
    6. `strict` (`BINGUX_BUDGET_GATE=1` when it is None) is the gate of an idle machine: any slow turn fails, and no canary excuses it.

    `once=False` judges a once kind in the report only, for a session that is part of a run judged as a whole: one session has so few
    first pictures and entries that a stall in one of them is no evidence, and a defect that repeats in each session is seen by the run.

    The report names the canary's rate, the limit, and each kind that failed with its count, its expected stalls and its slowest
    turns, so a failure says whether the machine or the code did it."""
    strict = strict_from_env() if strict is None else strict
    sessions = [(turns, canary or Canary()) for turns, canary in sessions]
    noisy = [] if strict else [at for at, (_, canary) in enumerate(sessions) if canary.noisy]
    judged = [pair for at, pair in enumerate(sessions) if at not in noisy]
    canary = Canary.pooled(canary for _, canary in judged)
    if sessions and not judged:
        report = "\n".join(
            [
                f"turn judge: {sum(turns.timed for turns, _ in sessions)} timed turns",
                f"turn judge: canary: {Canary.pooled(c for _, c in sessions).describe()}",
                f"turn judge: INCONCLUSIVE: the canary was charged over the budget in more than {NOISY_RATE:.0%} of its bursts in "
                f"{'the session' if len(sessions) == 1 else f'all {len(sessions)} sessions'}: the machine is too busy for a verdict on "
                f"{TURN_BUDGET_US // 1000} ms turns (BINGUX_BUDGET_GATE=1 judges them anyway)",
            ]
        )
        return TurnVerdict(True, report, inconclusive=True)

    alone: list[SlowTurn] = []
    slow: dict[str, list[SlowTurn]] = {}
    timed: dict[str, int] = {}
    cpu_ms: dict[str, float] = {}
    expected: dict[str, float] = {}
    # The sum over sessions of each session's expected stalls, squared (`dispersion_of`).
    expected_squared: dict[str, float] = {}
    session_totals: list[float] = []
    hot_expected: dict[str, float] = {}  # the same at the rate a hot kind may be excused at (`HOT_RATE_BOUND`)
    few_stalls: set[str] = set()  # kinds that a session whose canary saw too few stalls to trust its rate has turns of
    measured_over_run = exponent is not None
    if exponent is None:
        exponent = HAZARD_EXPONENT if strict else measured_exponent(canary for _, canary in judged)
    elif strict:
        exponent = HAZARD_EXPONENT
    slow_total = 0
    for turns, session_canary in judged:
        limit = session_canary.single_turn_limit_us
        slow_total += len(turns.slow)
        for turn in turns.slow:
            if turn_is_the_codes(turn, limit):
                alone.append(turn)
            else:
                slow.setdefault(turn.label, []).append(turn)
        for label, count in turns.turns.items():
            timed[label] = timed.get(label, 0) + count
        for label, us in turns.cpu_us.items():
            cpu_ms[label] = cpu_ms.get(label, 0.0) + us / 1000
        hot_rate = (
            min(session_canary.rate_upper, HOT_RATE_BOUND * session_canary.rate)
            if session_canary.stalls >= HOT_MIN_STALLS
            else None
        )
        session_total = 0.0
        for label, risk in turns.risk.items():
            linear = turns.linear.get(label)
            here = session_canary.expected_stalls(risk, linear, exponent)
            expected[label] = expected.get(label, 0.0) + here
            expected_squared[label] = expected_squared.get(label, 0.0) + here * here
            session_total += here
            if hot_rate is None:
                few_stalls.add(label)
            else:
                hot_expected[label] = hot_expected.get(label, 0.0) + session_canary.expected_stalls(
                    risk, linear, exponent, rate=hot_rate
                )
        session_totals.append(session_total)
    limit = max((c.single_turn_limit_us for _, c in judged), default=SINGLE_TURN_CEILING_US)
    once_kinds = max(1, sum(1 for label in timed if once_kind(label)))
    kinds = []
    for label in sorted(slow):
        turn_count = timed.get(label, 0)
        is_once = once_kind(label)
        excusable = expected.get(label, 0.0)
        if is_once:
            allowance = allowed_count(
                excusable, ONCE_RUN_ALPHA / once_kinds, dispersion_of(excusable, expected_squared.get(label, 0.0))
            )
        else:
            allowance = excusable + ALLOWANCE_DEVIATIONS * math.sqrt(excusable) + ALLOWANCE_SLACK
            if turn_count >= HOT_TURNS:
                # What the stalls may excuse of a hot kind is capped: at the measured rate and a margin when the canary measured the
                # power of the length too (the stalls it excuses are then the machine's own), at a share of the turns when it did not
                # or saw too few stalls to say what the rate is (HOT_RATE_BOUND, EXCUSE_SHARE).
                if label in few_stalls or exponent >= HAZARD_EXPONENT:
                    allowance = min(allowance, EXCUSE_SHARE * turn_count + ALLOWANCE_SLACK)
                else:
                    capped = hot_expected.get(label, 0.0)
                    allowance = min(allowance, capped + ALLOWANCE_DEVIATIONS * math.sqrt(capped) + ALLOWANCE_SLACK)
        if strict:
            allowance = 0.0
        ordered = tuple(sorted(slow[label], key=lambda turn: -turn.charged_us))
        kinds.append(
            KindVerdict(
                label,
                turn_count,
                ordered,
                cpu_ms.get(label, 0.0),
                expected.get(label, 0.0),
                allowance,
                is_once,
                gating=once or not is_once or strict,
            )
        )
    # The turns over BIG_TURN_US that are not alone: how many the stalls give, from the share of the canary's stalls that big and the
    # run's total expected stalls, at the over-dispersed tail of BIG_TURN_RUN_ALPHA.
    big = [turn for turns_of in slow.values() for turn in turns_of if turn.charged_us > BIG_TURN_US]
    pooled_canary = Canary.pooled(canary for _, canary in judged)
    big_share = pooled_canary.share_over_upper(BIG_TURN_US)
    big_expected = sum(session_totals) * big_share
    big_allowed = allowed_count(
        big_expected, BIG_TURN_RUN_ALPHA, dispersion_of(big_expected, sum((t * big_share) ** 2 for t in session_totals))
    )
    if strict:
        big_allowed = 0.0
    mostly_slow_plugins = []
    for plugin in sorted({label.partition("/")[0] for label in timed}):
        labels = [label for label in timed if label.startswith(f"{plugin}/") and not label.endswith("/write")]
        count = sum(len(turns) for label, turns in slow.items() if label in labels)
        total = sum(timed[label] for label in labels)
        if count >= PLUGIN_MAJORITY_MIN and count > MAJORITY_SHARE * total and not strict:
            mostly_slow_plugins.append(f"{plugin} ({count} of {total})")
    failures = []
    if alone:
        failures.append(
            f"{len(alone)} turn(s) over {limit / 1000:.0f} ms (more than any stall the canary saw) or asleep: the code spent it"
        )
    if len(big) > big_allowed:
        failures.append(
            f"{len(big)} turn(s) over {BIG_TURN_US // 1000} ms, and the stalls of this machine give at most {big_allowed:g} in "
            f"{1 - BIG_TURN_RUN_ALPHA:.0%} of runs ({big_expected:.2f} expected)"
        )
    failed = [kind for kind in kinds if not kind.ok]
    if failed:
        what = (
            "turn over the budget on an idle machine" if strict else "slow more often than the machine's stalls explain"
        )
        failures.append(
            f"{len(failed)} kind(s) of turn {what}: "
            + ", ".join(f"{kind.kind} ({len(kind.slow)} of {kind.turns})" for kind in failed)
        )
    if mostly_slow_plugins:
        failures.append(f"plugin(s) slow in most of their timed turns: {', '.join(mostly_slow_plugins)}")
    lines = [
        f"turn judge: {sum(turns.timed for turns, _ in judged)} timed turns, {slow_total} over the {TURN_BUDGET_US // 1000} ms budget",
        f"turn judge: canary: {canary.describe()}",
        *(
            [
                f"turn judge: a stall hit a turn at the power {exponent:.2f} of its length "
                + (
                    "(measured over the whole run)"
                    if measured_over_run
                    else f"(bursts of {canary.short_work_us / 1000:g} ms: {canary.short_stalls} stalls of "
                    f"{canary.short_bursts}, {canary.work_us / 1000:g} ms: {canary.stalls} of {canary.bursts})"
                )
            ]
            if exponent < HAZARD_EXPONENT
            else []
        ),
    ]
    if noisy:
        lines.append(
            f"turn judge: {len(noisy)} of {len(sessions)} session(s) left out: their canary was charged in more than {NOISY_RATE:.0%} of its bursts"
        )
    if strict:
        lines.append(
            f"turn judge: STRICT ({STRICT_ENV}=1, an idle machine): any turn over {TURN_BUDGET_US // 1000} ms fails; "
            f"one turn over {limit / 1000:.0f} ms is reported as the code's as well"
            + (
                f"; the canary was charged {canary.stalls} time(s), so the machine was not idle"
                if canary.stalls
                else ""
            )
        )
    else:
        lines.append(
            f"turn judge: a kind may have its expected stalls + {ALLOWANCE_DEVIATIONS} sqrt "
            f"+ {ALLOWANCE_SLACK} slow turns (a kind of {HOT_TURNS} turns or more: at most the stalls of {HOT_RATE_BOUND:g} times the measured rate), a once kind (first picture, "
            f"entry) the most that stalls alone give in all but {ONCE_RUN_ALPHA:.0%} of runs (shared among the once kinds), a kind or a plugin slow in over {MAJORITY_SHARE:.0%} of its turns fails; the canary's rate "
            f"is at its 95% upper bound; "
            f"one turn over {limit / 1000:.0f} ms fails alone"
        )
    lines += [f"turn judge: ALONE {turn}" for turn in alone[:REPORT_KINDS]]
    ordered = sorted(kinds, key=lambda kind: (kind.ok, -len(kind.slow)))
    for kind in ordered[:REPORT_KINDS]:
        mark = "ok  " if kind.ok and kind.gating else "info" if not kind.gating else "FAIL"
        lines.append(f"turn judge: {mark} {kind}")
        if not kind.ok:
            lines += [f"turn judge:      slowest: {turn}" for turn in kind.slow[:REPORT_TURNS]]
    if len(ordered) > REPORT_KINDS:
        lines.append(f"turn judge: ... and {len(ordered) - REPORT_KINDS} more kinds with slow turns")
    unmeasured = sum(turn.unmeasured for turns, _ in judged for turn in turns.slow)
    if unmeasured and not failures and not strict:
        # A slow turn whose scheduler figures the host could not read says nothing of a sleep or a switch: the judge has not seen
        # whether the code waited, so a run with such a turn is not a pass.
        lines.append(
            f"turn judge: INCONCLUSIVE: {unmeasured} slow turn(s) have no scheduler figures ({UNMEASURED_FIELD}): the host could not read "
            "the thread's run-queue wait or switches, so the judge cannot tell a wait of the code's from the machine's"
        )
        return TurnVerdict(True, "\n".join(lines), tuple(kinds), tuple(alone), slow_total, inconclusive=True)
    lines.append("turn judge: PASS" if not failures else "turn judge: FAIL: " + "; ".join(failures))
    return TurnVerdict(not failures, "\n".join(lines), tuple(kinds), tuple(alone), slow_total, strict=strict)


@dataclass(frozen=True)
class Finding:
    kind: str  # "error", "allowed" or "known"
    source: str
    line: str
    reason: str = ""

    def __str__(self) -> str:
        suffix = f"  [{self.kind}: {self.reason}]" if self.reason else ""
        return f"{self.source}: {self.line.strip()}{suffix}"


@dataclass
class LogReport:
    findings: list[Finding] = field(default_factory=list)
    stale: list[str] = field(default_factory=list)  # KNOWN_DEFECTS entries that matched nothing
    lines: int = 0
    turns: TurnLog = field(default_factory=TurnLog)  # the turns the logs time, and the ones over budget

    def judge_turns(self, canary: Canary | None, *, strict: bool | None = None) -> TurnVerdict:
        """The verdict on the turns of these logs (`judge_turns`)."""
        return judge_turns(self.turns, canary, strict=strict)

    @property
    def errors(self) -> list[Finding]:
        return [f for f in self.findings if f.kind == "error"]

    def of_kind(self, kind: str) -> list[Finding]:
        return [f for f in self.findings if f.kind == kind]

    def assert_clean(self) -> None:
        if self.errors:
            shown = "\n".join(f"  {finding}" for finding in self.errors[:25])
            more = f"\n  ... and {len(self.errors) - 25} more" if len(self.errors) > 25 else ""
            raise AssertionError(f"{len(self.errors)} error line(s) in the session logs:\n{shown}{more}")

    def summary(self) -> str:
        return (
            f"{self.lines} log lines: {len(self.errors)} errors, "
            f"{len(self.of_kind('allowed'))} allowed, {len(self.of_kind('known'))} known defects"
        )


def watchdog_saw_asleep_us(line: str) -> int | None:
    """How long the host's watchdog found the plugin thread asleep during the callback of a `slow callback` line, in microseconds:
    the callback's wall time times the share of the watchdog's looks that found it asleep. The looks come further apart than their
    nominal `sample_ms` on a loaded machine, so the count of asleep looks times `sample_ms` would read a long sleep as a short one.
    None when the line does not say how many looks there were."""
    watched, wall = WATCHED.search(line), WALL.search(line)
    if not watched or not wall or int(watched.group(1)) == 0:
        return None
    match = SLEPT_IN.search(line)
    asleep = (
        sum(int(count) for _, _, count in (item.rpartition("=") for item in match.group(1).split())) if match else 0
    )
    return int(wall.group(1)) * asleep // int(watched.group(1))


def asleep_finding(line: str, source: str) -> Finding | None:
    """An error finding for a `shell: slow callback` line whose callback was asleep for more than ASLEEP_LIMIT_US."""
    match = ASLEEP.search(line)
    if not match or int(match.group(1)) <= ASLEEP_LIMIT_US:
        return None
    counts = {name: int(count) for name, count in BLOCKED.findall(line)}
    watched = WATCHED.search(line)
    seen = watchdog_saw_asleep_us(line)
    watchdog_looked = bool(watched) and int(watched.group(2)) <= WATCH_GAP_LIMIT_MS and seen is not None
    if counts and counts.get("major_faults", 0) == 0 and counts.get("voluntary_switches", 0) <= MACHINE_SWITCHES:
        # A thread that gave up its CPU of its own accord at most MACHINE_SWITCHES times and read nothing from the disk did not wait
        # for much: the time went to the machine (a virtual machine whose host is busy takes the virtual CPU from a thread, and the
        # guest counts the time as the thread's own: `judge_turns`), not to a wait of the code. Not
        # only a thread that never blocked: a thread whose callback blocks once or twice (a lock it takes, a poll) is stalled as it
        # wakes or while it runs, so the callbacks that a stall made slow have 0, 1 or 2 switches (on a shared build machine, 76 of 78
        # `slow callback` lines of three runs of one suite had 2 or fewer, and 53 of them were charged 55 to 85 ms of CPU time, one stall's size). The
        # count alone cannot tell such a stall from one long wait with so few switches, so the watchdog decides when it looked often
        # enough: a thread it found asleep for half the limit or more was waiting on something other than the machine.
        waited_for_real = watchdog_looked and counts.get("voluntary_switches", 0) > 0 and seen * 2 >= ASLEEP_LIMIT_US
        if not waited_for_real:
            return None
    if watchdog_looked and seen * 2 < ASLEEP_LIMIT_US:
        # The host's watchdog looked at the thread at least every WATCH_GAP_LIMIT_MS and its share of asleep looks puts the sleep under
        # half the limit: the rest of the time it was on a CPU or in the run queue. A watchdog the machine kept from looking clears
        # nothing.
        return None
    return Finding(
        "error",
        source,
        line,
        f"a plugin callback was asleep for {int(match.group(1)) / 1000:.0f} ms (limit {ASLEEP_LIMIT_US // 1000} ms): "
        "it waited on something other than a CPU while it held the plugin thread of every plugin",
    )


def classify(line: str, source: str) -> Finding | None:
    """The finding for one line, or None when the line is not a candidate."""
    asleep = asleep_finding(line, source)
    if asleep:
        return asleep
    if not any(pattern.search(line) for pattern in FAILING):
        # Allowed and known rules may name lines the failing patterns miss (a plain warning).
        for pattern, reason in KNOWN_DEFECTS:
            if pattern.search(line):
                return Finding("known", source, line, reason)
        return None
    for pattern, reason in KNOWN_DEFECTS:
        if pattern.search(line):
            return Finding("known", source, line, reason)
    for pattern, reason in ALLOWED:
        if pattern.search(line):
            return Finding("allowed", source, line, reason)
    return Finding("error", source, line)


def machine_strike(finding: Finding, following: list[str]) -> Finding | None:
    """The finding turned `allowed` when `finding` is the compositor's strike on a callback that ran past 2 s and its `slow callback`
    line (one of the next lines of the log) shows the time went to the run queue: the callback waited for a CPU for nine tenths of its
    wall time and used little of one. A callback that was on a CPU the whole time (a decode, a layout loop) stays an error. The strike is the same stretch of time as the line that follows it, and that line has its own rule above."""
    strike = STRIKE.search(finding.line)
    if not strike:
        return None
    for line in following:
        slow = SLOW_CALLBACK.search(line)
        if (
            slow
            and slow.group("generation") == strike.group("generation")
            and slow.group("plugin") == strike.group("plugin")
            and int(slow.group("wall")) >= STRIKE_LIMIT_US
        ):
            if asleep_finding(line, finding.source):
                return None
            wall = int(slow.group("wall"))
            cpu, waited = CPU_US.search(line), RUNNABLE_WAIT_US.search(line)
            if not cpu or not waited or int(waited.group(1)) * 10 < wall * 9 or int(cpu.group(1)) * 10 > wall:
                return None
            return Finding(
                "allowed",
                finding.source,
                finding.line,
                "the compositor struck a callback that held the plugin thread for over 2 s, and its own slow-callback line shows the "
                "time went to the run queue (nine tenths of it waiting for a CPU, little used): a loaded machine, not a plugin",
            )
    return None


def scan_logs(sources: dict[str, Path], since: dict[str, int] | None = None) -> LogReport:
    """Classify the lines of each log. `since` maps a log name to the byte offset to start from."""
    report = LogReport()
    matched: set[str] = set()
    for name, path in sorted(sources.items()):
        try:
            with path.open("rb") as handle:
                handle.seek((since or {}).get(name, 0))
                text = handle.read().decode(errors="replace")
        except OSError:
            continue
        lines = text.splitlines()
        for index, line in enumerate(lines):
            report.lines += 1
            report.turns.add(line)
            finding = classify(line, name)
            if finding and finding.kind == "error":
                finding = machine_strike(finding, lines[index + 1 : index + 1 + STRIKE_LOOKAHEAD]) or finding
            if finding:
                report.findings.append(finding)
                if finding.kind == "known":
                    matched.add(finding.reason)
    if not since:  # a partial read cannot tell that an entry matched nothing
        report.stale = [reason for _, reason in KNOWN_DEFECTS if reason not in matched]
    return report
