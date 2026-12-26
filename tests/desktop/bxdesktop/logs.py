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

A `shell: slow turn` or `shell: slow write` line that `judge_turns` does not excuse. A turn's CPU time is not inflated by load,
but on an oversubscribed virtual machine the host takes a running thread's virtual CPU away for tens of milliseconds and the guest
charges that time to the thread's CPU clock, in quanta of about 65 to 70 ms. `judge_turns` reads the quantum and the rate of that
on the same machine from the stall canary (`tests/lib/stall-canary.c`, started with each session), and judges a log against them.

A rule is a regular expression and a reason. There is no blanket "ignore
warnings" and no rule without a reason; add the narrowest pattern that works.
"""

from __future__ import annotations

import math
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

# The stall that the host of a virtual machine causes is charged to the running thread's CPU clock in quanta of about 65 to 70 ms,
# measured as 61 to 73 ms on an oversubscribed build machine. A canary that saw too few stalls to measure the quantum of its machine
# uses this.
DEFAULT_QUANTUM_US = (61_000, 73_000)
# A stall hits a turn at any point of its work, so a turn that a stall of one quantum made slow was charged the quantum plus its own
# work: a band starts a little under the smallest quantum seen (the canary's work is measured to a few percent) and ends a work time
# over the largest. The work of a turn that a stall hits is a few ms to about a dozen.
BAND_BELOW_US = 6_000
BAND_ABOVE_US = 12_000
# A turn that took two stalls was charged two quanta; a third is too unlikely to be told from a defect.
STALL_QUANTA = 2
# Stalls needed to trust the quantum that the canary measured; fewer use DEFAULT_QUANTUM_US.
MIN_STALLS_FOR_QUANTUM = 8
# A quantum so small that a band starts under twice the budget cannot be told from work: a band there would hold real misses.
MIN_BAND_START_US = 2 * TURN_BUDGET_US
# One-sided 95% normal quantile, for the upper bound of the canary's stall rate.
Z_95 = 1.645
# A stall-shaped turn whose line also shows it asleep for this long (on neither a CPU nor the run queue) is not excused: the stall
# explains the CPU time and not the sleep. Half the limit of a slow callback.
STALL_ASLEEP_LIMIT_US = ASLEEP_LIMIT_US // 2

# The host's warnings for a turn or a picture write over its budget.
SLOW_LINE = re.compile(r"shell: slow (turn|write)\b")
# Every other record of one turn of the plugin thread: the host's `shell-turn` (a turn that painted or took 0.3 ms) and `shell-entry`
# lines (BINGUX_SHELL_TIMING=1), and the turn lines of a plugin that times its own callbacks (`window-frames-turn`).
TIMED_LINE = re.compile(r"\bshell-turn |\bshell-entry |\bwindow-frames-turn ")
FIELD = re.compile(r"\b(\w+)=(\d+)\b")
# The plugin a line names: `plugin="dock"` where the compositor adds the field, else the text the host and the plugins write.
OWNER = re.compile(r'\bplugin="?([\w-]+)|\bentry of ([\w-]+):|\bslow turn \([^)]*\): ([\w-]+) turn=')


@dataclass
class TurnLog:
    """What a log says of the plugin thread's turns: how many were timed, and the lines of those over budget."""

    timed: int = 0
    slow: list[str] = field(default_factory=list)

    def add(self, line: str) -> None:
        if SLOW_LINE.search(line):
            self.slow.append(line)
            self.timed += 1
        elif TIMED_LINE.search(line):
            self.timed += 1

    @classmethod
    def from_lines(cls, lines: Iterable[str]) -> TurnLog:
        log = cls()
        for line in lines:
            log.add(line)
        return log


@dataclass(frozen=True)
class Canary:
    """What the stall canary (`tests/lib/stall-canary.c`) measured: the bursts it ran and how much CPU time each stall was charged.

    The canary does a fixed amount of work and sleeps, and logs each burst that is charged over the turn budget. The work is the
    same every time, so a burst that is charged more has the machine's stall in it and nothing else: `excess_us` is the charge beyond
    the work, one number for each stall."""

    bursts: int = 0
    work_us: int = 0
    excess_us: tuple[int, ...] = ()

    @property
    def stalls(self) -> int:
        return len(self.excess_us)

    @property
    def rate(self) -> float:
        return self.stalls / self.bursts if self.bursts else 0.0

    @property
    def rate_upper(self) -> float:
        """The upper bound of the stall rate at 95% confidence (Wilson). A short session has few bursts, and a rate read off a
        handful of them says little. 0 when the canary ran no burst: with no measurement there is nothing to be lenient for."""
        n = self.bursts
        if not n:
            return 0.0
        p = self.rate
        centre = p + Z_95 * Z_95 / (2 * n)
        spread = Z_95 * math.sqrt(p * (1 - p) / n + Z_95 * Z_95 / (4 * n * n))
        return min(1.0, (centre + spread) / (1 + Z_95 * Z_95 / n))

    def quantum_us(self) -> tuple[int, int, bool]:
        """The smallest and the largest charge of one stall, and whether they were measured (else DEFAULT_QUANTUM_US)."""
        if self.stalls < MIN_STALLS_FOR_QUANTUM:
            return (*DEFAULT_QUANTUM_US, False)
        ordered = sorted(self.excess_us)
        median = ordered[len(ordered) // 2]
        # A burst that two stalls hit, or a short one, is not the quantum: keep what is within half of the median to either side.
        single = [value for value in ordered if median / 2 <= value <= median * 3 / 2]
        return (min(single), max(single), True)

    def bands_us(self) -> list[tuple[int, int]]:
        """The CPU times, in microseconds, of a turn that one stall (and two) made slow: `(lowest, highest)` for each."""
        low, high, _ = self.quantum_us()
        bands = [(k * low - BAND_BELOW_US, k * high + BAND_ABOVE_US) for k in range(1, STALL_QUANTA + 1)]
        return bands if bands[0][0] >= MIN_BAND_START_US else []

    def describe(self) -> str:
        if not self.bursts:
            return "no canary ran (no stall is excused beyond the 2 that the allowance always has)"
        low, high, measured = self.quantum_us()
        return (
            f"{self.bursts} bursts, {self.stalls} charged over the budget ({self.rate:.1%}, at most {self.rate_upper:.1%} at 95%); "
            f"one stall is {low / 1000:.0f}-{high / 1000:.0f} ms ({'measured' if measured else 'the default: too few stalls to measure'})"
        )

    @classmethod
    def parse(cls, text: str) -> Canary:
        bursts, work, excess = 0, 0, []
        for line in text.splitlines():
            if not line.startswith("canary "):
                continue
            fields = {name: int(value) for name, value in FIELD.findall(line)}
            if line.startswith("canary start"):
                work = fields.get("work_us", 0)
            elif line.startswith("canary stall") and "n" in fields and "cpu_us" in fields:
                bursts = max(bursts, fields["n"])
                excess.append(max(0, fields["cpu_us"] - work))
            elif line.startswith("canary bursts") and "n" in fields:
                bursts = max(bursts, fields["n"])
        return cls(bursts, work, tuple(excess))

    @classmethod
    def read(cls, path: Path) -> Canary:
        try:
            return cls.parse(path.read_text(errors="replace"))
        except OSError:
            return cls()

    @classmethod
    def pooled(cls, canaries: Iterable[Canary]) -> Canary:
        """The canaries of several sessions of one run as one: the machine's stall rate does not change with the session."""
        canaries = list(canaries)
        return cls(
            sum(c.bursts for c in canaries),
            next((c.work_us for c in canaries if c.work_us), 0),
            tuple(value for c in canaries for value in c.excess_us),
        )


@dataclass(frozen=True)
class SlowTurn:
    """One `slow turn` or `slow write` line, read."""

    kind: str  # "turn" or "write"
    plugin: str
    charged_us: int  # the CPU time the budget is judged on: a turn's apart from its picture writes, or a write's
    asleep_us: int | None  # wall time on neither a CPU nor the run queue; None when the line does not say
    line: str

    @classmethod
    def read(cls, line: str) -> SlowTurn:
        fields = {name: int(value) for name, value in FIELD.findall(line)}
        kind = SLOW_LINE.search(line).group(1)
        cpu = fields.get("cpu_us", 0)
        charged = fields.get("write_cpu_us", 0) if kind == "write" else cpu - fields.get("write_cpu_us", 0)
        asleep = None
        if {"total_us", "cpu_us", "runnable_wait_us"} <= fields.keys():
            asleep = max(0, fields["total_us"] - cpu - fields["runnable_wait_us"])
        owner = OWNER.search(line)
        plugin = next((name for name in owner.groups() if name), "?") if owner else "?"
        return cls(kind, plugin, charged, asleep, line)

    def stall_shaped(self, bands: list[tuple[int, int]]) -> bool:
        if self.asleep_us is not None and self.asleep_us > STALL_ASLEEP_LIMIT_US:
            return False
        return any(low <= self.charged_us <= high for low, high in bands)

    def __str__(self) -> str:
        return f"{self.plugin} slow {self.kind}, {self.charged_us / 1000:.1f} ms of cpu: {self.line.strip()[:400]}"


@dataclass(frozen=True)
class TurnVerdict:
    ok: bool
    report: str
    misses: tuple[SlowTurn, ...] = ()
    stall_shaped: int = 0
    allowed: float = 0.0

    def assert_ok(self) -> None:
        """Print the report, and raise it when the run fails."""
        print(self.report)
        if not self.ok:
            raise AssertionError(self.report)


def judge_turns(turns: TurnLog, canary: Canary | None) -> TurnVerdict:
    """Judge the turns of a log against the 5 ms budget on a machine that may take CPU time from a running thread.

    A thread's CPU clock does not run while the thread waits for a CPU, so load does not inflate a turn. A virtual machine whose host
    is busy does: it takes the virtual CPU from a thread that is running and the guest charges the time to that thread, in quanta of
    about 65 to 70 ms, wherever in its work the thread happens to be. The canary measures the quantum (`Canary.bands_us`) and how
    often it happens (`Canary.rate`) on this machine in these minutes. So:

    1. A turn over the budget whose CPU time is inside a band (one quantum and the turn's own work, or two) is stall-shaped: it is
       reported and is no failure by itself.
    2. A turn over the budget anywhere else (from the budget up to the first band, between the bands, over the last) is a miss and
       fails the run. A defect repeats, and the repeats that no stall hit are charged what they cost.
    3. A defect that costs 55 to 85 ms each time is inside a band, so the stall-shaped turns are counted as well: a run fails when
       they pass what the stall rate explains for the turns it timed, p*N + 3*sqrt(p*N) + 2, with p the canary's stall rate (its
       upper bound at 95%, which a canary of few bursts needs) and N the number of turns the log timed.
    4. A turn whose line shows it asleep (on neither a CPU nor the run queue) for half the limit of a slow callback is not excused:
       the stall explains the CPU time and not the sleep.

    The report names the bands, the canary's rate and the allowance, so a failure says whether the machine or the code did it."""
    canary = canary or Canary()
    bands = canary.bands_us()
    slow = [SlowTurn.read(line) for line in turns.slow]
    stalled = [turn for turn in slow if turn.stall_shaped(bands)]
    misses = tuple(turn for turn in slow if not turn.stall_shaped(bands))
    rate = canary.rate_upper
    expected = rate * turns.timed
    allowed = expected + 3 * math.sqrt(expected) + 2
    failures = []
    if misses:
        failures.append(
            f"{len(misses)} turn(s) over the {TURN_BUDGET_US // 1000} ms budget by an amount that is no stall: the code spent it"
        )
    if len(stalled) > allowed:
        failures.append(
            f"{len(stalled)} stall-shaped turns, more than the {allowed:.0f} that the machine's stall rate explains for "
            f"{turns.timed} timed turns: the code spends the stall's time"
        )
    shown = (
        "; ".join(f"{low / 1000:.0f}-{high / 1000:.0f} ms" for low, high in bands)
        or "nothing (a stall is too small to tell from work)"
    )
    lines = [
        f"turn judge: {turns.timed} timed turns, {len(slow)} over the {TURN_BUDGET_US // 1000} ms budget: "
        f"{len(stalled)} stall-shaped, {len(misses)} not",
        f"turn judge: canary: {canary.describe()}",
        f"turn judge: stall-shaped is {shown}; allowance {allowed:.0f} stall-shaped turns "
        f"(p {rate:.1%} x N {turns.timed}, + 3 sqrt + 2)",
    ]
    lines += [f"turn judge: MISS {turn}" for turn in misses[:25]]
    if len(misses) > 25:
        lines.append(f"turn judge: ... and {len(misses) - 25} more")
    lines.append("turn judge: PASS" if not failures else "turn judge: FAIL: " + "; ".join(failures))
    return TurnVerdict(not failures, "\n".join(lines), misses, len(stalled), allowed)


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

    def judge_turns(self, canary: Canary | None) -> TurnVerdict:
        """The verdict on the turns of these logs (`judge_turns`)."""
        return judge_turns(self.turns, canary)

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
        # guest counts the time as the thread's own, in quanta of about 65 to 70 ms: `judge_turns`), not to a wait of the code. Not
        # only a thread that never blocked: a thread whose callback blocks once or twice (a lock it takes, a poll) is stalled as it
        # wakes or while it runs, so the callbacks that a stall made slow have 0, 1 or 2 switches (on a shared build machine, 76 of 78
        # `slow callback` lines of three runs of one suite had 2 or fewer, and 53 of them were charged 55 to 85 ms of CPU time). The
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
        for line in text.splitlines():
            report.lines += 1
            report.turns.add(line)
            finding = classify(line, name)
            if finding:
                report.findings.append(finding)
                if finding.kind == "known":
                    matched.add(finding.reason)
    if not since:  # a partial read cannot tell that an entry matched nothing
        report.stale = [reason for _, reason in KNOWN_DEFECTS if reason not in matched]
    return report
