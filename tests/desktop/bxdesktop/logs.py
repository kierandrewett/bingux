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

One more line fails a run with no pattern of its own: a `shell: slow callback` line of the shell host whose `asleep_us` passes
ASLEEP_LIMIT_US. Every native plugin's callbacks run on the compositor's one plugin thread, so a callback that sleeps (on a lock, a
join, a child, the bus or the disk) holds every plugin, whatever the load of the machine: the host times its CPU time and its time
in the run queue apart from the rest (`bingux_shell_host::timing::Meter`), and only the rest counts. A stretch of the rest in which the
thread neither gave up its CPU (`voluntary_switches=0`) nor read a page from the disk (`major_faults=0`) is no wait of the code: the
host of a virtual machine took the time from a thread that was running, and the line does not fail the run. The same goes for a line
whose watchdog fields (`watch_looks`, `slept_in`) show the watchdog found the thread asleep for under half of ASLEEP_LIMIT_US.

The paint check is another: every session runs with `BINGUX_UI_PAINT_CHECK=1`, so each frame that a bingux-ui root painted in parts is
compared with a paint of all of its tree, and the line it logs when they differ (`PAINT_MISMATCH`) fails the run.

A rule is a regular expression and a reason. There is no blanket "ignore
warnings" and no rule without a reason; add the narrowest pattern that works.
"""

from __future__ import annotations

import re
from dataclasses import dataclass, field
from pathlib import Path

# The line of the content library's paint check (`BINGUX_UI_PAINT_CHECK`, `crates/ui/src/embed/core.rs`) when a frame painted in
# parts differs from a paint of all of the tree: the damage missed a node.
PAINT_MISMATCH = re.compile(r"\[embed\] a repaint of part of the picture differs from a repaint of all of it")

# What the sessions of this process found, one line each (the log and the line), in the order they ended: `Session.stop` adds to
# it from the logs of the session, and the run's fixtures fail the test that ran the session (`tests/desktop/conftest.py`).
PAINT_MISMATCHES: list[str] = []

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
        PAINT_MISMATCH.pattern,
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
    if counts and not any(counts.values()):
        # The thread never gave up its CPU and read no page from the disk: the time went to the machine (a virtual machine whose host
        # is busy takes it from a thread that is running), not to a wait of the code.
        return None
    watched = WATCHED.search(line)
    seen = watchdog_saw_asleep_us(line)
    if watched and int(watched.group(2)) <= WATCH_GAP_LIMIT_MS and seen is not None and seen * 2 < ASLEEP_LIMIT_US:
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
            finding = classify(line, name)
            if finding:
                report.findings.append(finding)
                if finding.kind == "known":
                    matched.add(finding.reason)
    if not since:  # a partial read cannot tell that an entry matched nothing
        report.stale = [reason for _, reason in KNOWN_DEFECTS if reason not in matched]
    return report


def record_paint_mismatches(session: str, logs_dir: Path) -> list[str]:
    """The lines of the paint check in the logs of a session that has ended, added to `PAINT_MISMATCHES` and returned."""
    found: list[str] = []
    for path in sorted(logs_dir.glob("*.log")):
        try:
            text = path.read_text(errors="replace")
        except OSError:
            continue
        found += [
            f"{session}/{path.name}: {line.strip()[:600]}" for line in text.splitlines() if PAINT_MISMATCH.search(line)
        ]
    PAINT_MISMATCHES.extend(found)
    return found
