"""The log policy: what fails a run, what is allowed and why, what is a known defect."""

import re
from pathlib import Path

import pytest

from bxdesktop import logs

pytestmark = pytest.mark.fast


@pytest.mark.parametrize(
    "line",
    [
        "(gnoblin:18): libmutter-CRITICAL **: 00:20:46.1: meta_foo: assertion 'x' failed",
        " ERROR quickshell.something: it broke",
        "  WARN scene: file:///x/Y.qml[3:1]: ReferenceError: nope is not defined",
        "  WARN scene: file:///x/Y.qml[3:1]: TypeError: undefined is not a function",
        "Traceback (most recent call last):",
        "thread 'main' panicked at src/main.rs:3:1",
        "Segmentation fault (core dumped)",
    ],
)
def test_error_lines_fail(line):
    assert logs.classify(line, "x.log").kind == "error"


@pytest.mark.parametrize(
    "line",
    [
        "libmutter-Message: Running Mutter (using mutter 51.0) as a Wayland display server",
        "  INFO: Configuration Loaded",
        "  WARN qml: [bingux-metrics] 2",
        "> Warning:          Could not resolve keysym XF86OK",
        "",
    ],
)
def test_ordinary_lines_are_ignored(line):
    assert logs.classify(line, "x.log") is None


def test_allowed_lines_are_kept_with_their_reason():
    finding = logs.classify("(mutter-devkit:71): Gtk-WARNING **: 00:20:46.714: Failed to open display", "g.log")
    assert finding is None  # a plain warning is not a candidate at all
    finding = logs.classify(
        " ERROR quickshell.service.pipewire.loop: Failed to connect pipewire context. Errno: 112", "g"
    )
    assert finding.kind == "allowed" and "PipeWire" in finding.reason


def test_every_rule_has_a_reason_and_compiles():
    for pattern, reason in [*logs.ALLOWED, *logs.KNOWN_DEFECTS]:
        assert isinstance(pattern, re.Pattern)
        assert len(reason) > 20, f"{pattern.pattern}: say why this line is expected"


def test_a_known_defect_does_not_fail_and_a_stale_one_is_reported(tmp_path: Path, monkeypatch):
    monkeypatch.setattr(logs, "KNOWN_DEFECTS", [(re.compile("sidebarCustomise"), "tracked in the issue list: sidebar")])
    log = tmp_path / "gnoblin.log"
    log.write_text("  WARN scene: TerminalSidebar.qml[973:-1]: ReferenceError: sidebarCustomise is not defined\n")
    report = logs.scan_logs({"gnoblin.log": log})
    report.assert_clean()
    assert [f.kind for f in report.findings] == ["known"]
    assert report.stale == []
    log.write_text("nothing wrong\n")
    assert logs.scan_logs({"gnoblin.log": log}).stale == ["tracked in the issue list: sidebar"]


def test_assert_clean_names_the_lines(tmp_path: Path):
    log = tmp_path / "s.log"
    log.write_text(" ERROR a: first\nfine\n ERROR b: second\n")
    with pytest.raises(AssertionError, match=r"2 error line\(s\)[\s\S]*first[\s\S]*second"):
        logs.scan_logs({"s.log": log}).assert_clean()


def test_only_lines_after_the_cursor_are_read(tmp_path: Path):
    log = tmp_path / "s.log"
    log.write_text(" ERROR old\n")
    cursor = {"s.log": log.stat().st_size}
    with log.open("a") as handle:
        handle.write("fine\n")
    assert not logs.scan_logs({"s.log": log}, cursor).errors
    with log.open("a") as handle:
        handle.write(" ERROR new\n")
    assert [f.line for f in logs.scan_logs({"s.log": log}, cursor).errors] == [" ERROR new"]


SLEEPING = (
    "WARN   compositor/core         shell: slow callback (wall time over 100 ms; the compositor strikes one at 2000 ms): "
    "wall_us=2084777 cpu_us=2934 runnable_wait_us=69 asleep_us={asleep} pump_us=2084775 arm_us=1 prepare_us=0  "
    'generation=28 plugin="top-bar"'
)


def test_a_callback_asleep_for_over_a_tenth_of_a_second_fails():
    finding = logs.classify(SLEEPING.format(asleep=2081773), "gnoblin.log")
    assert finding.kind == "error"
    assert "asleep for 2082 ms" in finding.reason
    assert logs.classify(SLEEPING.format(asleep=100001), "gnoblin.log").kind == "error"


def test_a_callback_that_only_waited_for_a_cpu_or_slept_briefly_does_not():
    assert logs.classify(SLEEPING.format(asleep=100000), "gnoblin.log") is None
    assert logs.classify(SLEEPING.format(asleep=155), "gnoblin.log") is None
    busy = SLEEPING.replace("cpu_us=2934", "cpu_us=99861").replace("runnable_wait_us=69", "runnable_wait_us=2000000")
    assert logs.classify(busy.format(asleep=9), "gnoblin.log") is None


def test_time_the_machine_took_from_a_thread_that_never_blocked_is_not_a_sleep():
    taken = SLEEPING.replace("prepare_us=0", "prepare_us=0 voluntary_switches=0 forced_switches=1 major_faults=0")
    assert logs.classify(taken.format(asleep=250000), "gnoblin.log") is None
    waited = taken.replace("voluntary_switches=0", "voluntary_switches=1")
    assert logs.classify(waited.format(asleep=250000), "gnoblin.log").kind == "error"
    paged = taken.replace("major_faults=0", "major_faults=3")
    assert logs.classify(paged.format(asleep=250000), "gnoblin.log").kind == "error"


def test_a_callback_the_watchdog_did_not_find_asleep_is_not_a_sleep_and_one_it_did_is():
    base = SLEEPING.replace(
        "prepare_us=0", "prepare_us=0 voluntary_switches=5 forced_switches=1 major_faults=0"
    ).replace("wall_us=2084777", "wall_us=160000")

    def watched(fields: str) -> str:
        return base.replace("generation=28", f"{fields}  generation=28").format(asleep=155000)

    # 1 of 70 looks found it asleep: about 2 ms of the 160 ms.
    assert logs.classify(watched("slept_in=[D:-=1] sample_ms=2 watch_looks=70 watch_gap_ms=4"), "gnoblin.log") is None
    # 75 of 90 looks: about 133 ms.
    long = watched("slept_in=[S:futex_do_wait=70 D:-=5] sample_ms=2 watch_looks=90 watch_gap_ms=4")
    assert logs.classify(long, "gnoblin.log").kind == "error"
    # Looks 8 ms apart, not the nominal 2: 19 of 20 asleep is about 152 ms, not 19 x 2 = 38 ms.
    sparse = watched("slept_in=[S:futex_do_wait=19] sample_ms=2 watch_looks=20 watch_gap_ms=8")
    assert logs.classify(sparse, "gnoblin.log").kind == "error"
    # A watchdog that went 92 ms without a look could have missed the wait: its count clears nothing.
    starved = watched("slept_in=[D:-=1] sample_ms=2 watch_looks=12 watch_gap_ms=92")
    assert logs.classify(starved, "gnoblin.log").kind == "error"
    # Without the watchdog's fields the counts decide, as before.
    assert logs.classify(base.format(asleep=155000), "gnoblin.log").kind == "error"


def test_a_named_callback_line_is_read_too(tmp_path: Path):
    named = SLEEPING.replace("shell: slow callback (", "shell: slow callback emit (")
    log = tmp_path / "gnoblin.log"
    log.write_text(named.format(asleep=250000) + "\n")
    with pytest.raises(AssertionError, match=r"1 error line\(s\)[\s\S]*asleep for 250 ms"):
        logs.scan_logs({"gnoblin.log": log}).assert_clean()


MISMATCH = (
    "[embed] a repaint of part of the picture differs from a repaint of all of it: 14 bytes, the first at (3, 4) of 360x440 "
    "(...), painted in [[0, 0, 10, 10]]; the nodes that draw there:"
)


def test_a_line_of_the_paint_check_fails_a_run(tmp_path: Path):
    assert logs.classify(MISMATCH, "gnoblin.log").kind == "error"
    log = tmp_path / "gnoblin.log"
    log.write_text(MISMATCH + "\n")
    with pytest.raises(AssertionError, match=r"1 error line\(s\)"):
        logs.scan_logs({"gnoblin.log": log}).assert_clean()


def test_the_lines_of_the_paint_check_of_an_ended_session_are_recorded(tmp_path: Path, monkeypatch):
    monkeypatch.setattr(logs, "PAINT_MISMATCHES", [])
    (tmp_path / "gnoblin.log").write_text("quiet\n" + MISMATCH + "\nmore\n")
    (tmp_path / "other.log").write_text("quiet\n")
    found = logs.record_paint_mismatches("window-tools-x", tmp_path)
    assert [line.split(": ", 1)[0] for line in found] == ["window-tools-x/gnoblin.log"]
    assert logs.PAINT_MISMATCHES == found
