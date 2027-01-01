"""A process the harness starts does not outlive the test that started it: not when the test ends, not when it fails half way, not when
the test process is killed.

Each case marks its processes with an environment variable no other process has (they inherit it), and counts what is left by
looking for the mark in `/proc`, so a grandchild of a loader is found as well as the loader.
"""

from __future__ import annotations

import os
import signal
import subprocess
import sys
import tempfile
import textwrap
import time
import types
import uuid
from pathlib import Path

import pytest
from bxdesktop import load, procguard

pytestmark = pytest.mark.fast

DESKTOP = Path(__file__).resolve().parents[1]
MARK = "BXD_PROCGUARD_MARK"


def marked(token: str) -> list[int]:
    """The running processes that carry the mark: the stand-in's children, and theirs."""
    found = []
    needle = f"{MARK}={token}".encode()
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        try:
            if needle in (entry / "environ").read_bytes().split(b"\0"):
                found.append(int(entry.name))
        except OSError:  # gone, a zombie (no environment to read) or not ours
            continue
    return found


def wait_gone(token: str, timeout: float = 10.0) -> list[int]:
    deadline = time.monotonic() + timeout
    left = marked(token)
    while left and time.monotonic() < deadline:
        time.sleep(0.05)
        left = marked(token)
    return left


def wait_until_running(token: str, command: list[str], count: int, timeout: float = 10.0) -> list[int]:
    """The marked processes whose command line is `command`, once there are `count` of them (or what there is at the timeout).

    `sh -c "setpriv --pdeathsig KILL sleep 600"` forks first and sets the death signal only when `setpriv` runs. A child
    whose parent dies before that has nobody to signal it, so a program started through `DIE_WITH_PARENT_PREFIX` is guarded
    once its command line is its own. On a cold machine that takes long enough to lose the race against an immediate kill.
    """
    deadline = time.monotonic() + timeout
    while True:
        running = []
        for pid in marked(token):
            try:
                argv = (Path("/proc") / str(pid) / "cmdline").read_bytes().rstrip(b"\0").split(b"\0")
            except OSError:
                continue
            if [
                os.path.basename(argv[0].decode(errors="replace")),
                *(a.decode(errors="replace") for a in argv[1:]),
            ] == command:
                running.append(pid)
        if len(running) >= count or time.monotonic() >= deadline:
            return running
        time.sleep(0.05)


def kill_marked(token: str) -> None:
    """Never leave a failed case's processes behind: only what carries this case's own mark."""
    for pid in marked(token):
        try:
            os.kill(pid, signal.SIGKILL)
        except ProcessLookupError:
            pass


@pytest.fixture
def token():
    value = uuid.uuid4().hex
    yield value
    kill_marked(value)


def stand_in(code: str, token: str) -> subprocess.Popen:
    """A Python process standing for the test process: it runs `code` (with `procguard` and `load` imported), prints `ready`, and
    waits to be told what to do. It is not itself guarded, as pytest is not.

    It takes Ctrl+C as an interpreter started from a terminal does, whatever its parent left set: a job started in the background
    inherits SIGINT ignored, and an interpreter that starts with SIGINT ignored never raises KeyboardInterrupt."""
    program = (
        "import signal, sys, time\n"
        "signal.signal(signal.SIGINT, signal.default_int_handler)\n"
        f"sys.path.insert(0, {str(DESKTOP)!r})\n"
        "from bxdesktop import load, procguard\n"
        + textwrap.dedent(code)
        + "\nprint('ready', flush=True)\ntime.sleep(600)\n"
    )
    process = subprocess.Popen(
        [sys.executable, "-c", program],
        env={**os.environ, MARK: token},
        stdout=subprocess.PIPE,
        text=True,
        start_new_session=True,
    )
    assert process.stdout is not None
    assert process.stdout.readline().strip() == "ready", "the stand-in did not start its processes"
    return process


def spin_and_sleep(grandchild: bool = True) -> str:
    """Three processes of the kinds a test starts: a busy loop, a program, and a shell with a child of its own."""
    child = procguard.DIE_WITH_PARENT_PREFIX + "sleep 600" if grandchild else "sleep 600"
    return (
        "procguard.popen(['sh', '-c', 'while :; do :; done'])\n"
        "procguard.popen(['sleep', '600'])\n"
        f"procguard.popen(['sh', '-c', {child + '; true'!r}])\n"
    )


def test_the_processes_of_a_killed_test_process_die_with_it(token):
    parent = stand_in(spin_and_sleep(), token)
    try:
        assert len(marked(token)) >= 4, "the stand-in, its three children and the child of the shell"
        assert len(wait_until_running(token, ["sleep", "600"], 2)) == 2, (
            "both `sleep 600` run, one of them under `setpriv`"
        )
        parent.send_signal(signal.SIGKILL)
        parent.wait(10)
        assert wait_gone(token) == []
    finally:
        parent.kill()
        parent.wait()
        parent.stdout.close()


def test_the_processes_of_a_test_process_that_exits_are_ended_at_exit(token):
    parent = stand_in(spin_and_sleep(), token)
    try:
        parent.send_signal(signal.SIGINT)  # a KeyboardInterrupt: the interpreter exits and runs its exit hooks
        parent.wait(30)
        assert wait_gone(token, timeout=2.0) == []
    finally:
        parent.kill()
        parent.wait()
        parent.stdout.close()


def test_a_cold_and_busy_machine_leaves_nothing_when_its_test_process_is_killed(token):
    with tempfile.TemporaryDirectory(dir=os.environ.get("BINGUX_TEST_TMP", "/var/tmp")) as scratch:
        probe = subprocess.run(
            ["dd", "if=/dev/zero", f"of={scratch}/probe", "bs=4k", "count=1", "oflag=direct"], capture_output=True
        )
        if probe.returncode != 0:
            pytest.skip("the scratch directory's file system does not take direct writes")
        parent = stand_in(
            f"""
            machine = load.ColdBusyMachine({scratch!r} + '/load', burners=2, readers=2, writers=2, read_mb=1, write_mb=1, settle=0.3)
            machine.__enter__()
            """,
            token,
        )
        try:
            assert len(marked(token)) >= 7, "the stand-in and its six loaders"
            parent.send_signal(signal.SIGKILL)
            parent.wait(10)
            assert wait_gone(token) == []
        finally:
            parent.kill()
            parent.wait()
            parent.stdout.close()


def test_a_machine_that_fails_while_it_starts_ends_the_load_it_had_started(token, tmp_path, monkeypatch):
    monkeypatch.setenv(MARK, token)

    def refuse(_seconds):
        raise RuntimeError("the test was interrupted")

    monkeypatch.setattr(load, "time", types.SimpleNamespace(sleep=refuse))
    machine = load.ColdBusyMachine(tmp_path / "load", burners=2, readers=1, writers=1, read_mb=1, write_mb=1)
    scratch = subprocess.run(
        ["dd", "if=/dev/zero", f"of={tmp_path}/probe", "bs=4k", "count=1", "oflag=direct"], capture_output=True
    )
    if scratch.returncode != 0:
        pytest.skip("the scratch directory's file system does not take direct writes")
    with pytest.raises(RuntimeError, match="interrupted"):
        machine.__enter__()
    assert wait_gone(token) == []
    assert procguard.live() == []


def test_a_load_ends_with_its_block_and_with_the_block_that_raised(token, monkeypatch):
    monkeypatch.setenv(MARK, token)
    with load.CpuLoad(burners=3, settle=0.1):
        assert len(marked(token)) == 3
    assert wait_gone(token) == []
    with pytest.raises(ZeroDivisionError):
        with load.CpuLoad(burners=3, settle=0.1):
            1 / 0
    assert wait_gone(token) == []


def test_terminate_ends_the_program_and_what_it_started(token, monkeypatch):
    monkeypatch.setenv(MARK, token)
    process = procguard.popen(["sh", "-c", "sleep 600 & sleep 600 & wait"])
    deadline = time.monotonic() + 5
    while len(marked(token)) < 3 and time.monotonic() < deadline:
        time.sleep(0.02)
    assert len(marked(token)) == 3
    procguard.terminate(process)
    assert marked(token) == []
    assert process.returncode is not None


def test_terminate_ends_a_program_that_ignores_sigterm_and_one_that_is_stopped(token, monkeypatch):
    monkeypatch.setenv(MARK, token)
    deaf = procguard.popen(["sh", "-c", "trap '' TERM; while :; do sleep 1; done"])
    stopped = procguard.popen(["sleep", "600"])
    time.sleep(0.3)
    stopped.send_signal(signal.SIGSTOP)
    procguard.terminate_all([deaf, stopped], grace=1.0)
    assert marked(token) == []


def test_a_process_that_asks_for_its_own_group_or_hook_is_refused():
    with pytest.raises(TypeError):
        procguard.popen(["true"], start_new_session=False)
    with pytest.raises(TypeError):
        procguard.popen(["true"], preexec_fn=lambda: None)


def test_the_prefix_runs_its_program_for_its_own_shell_and_not_for_one_that_is_gone(tmp_path):
    prefix = procguard.DIE_WITH_PARENT_PREFIX
    if not prefix:
        pytest.skip("util-linux's setpriv is not installed")
    marker = tmp_path / "ran"
    asked = subprocess.run(["sh", "-c", f"{prefix}touch {marker}"], check=False)
    assert asked.returncode == 0 and marker.exists(), "the program starts under the shell that asked for the prefix"
    marker.unlink()
    # `$0` of the checking shell is the PID of the shell that wanted the program. A PID that is not the parent's is what a shell
    # that died first leaves (the parent is then init or the reaper).
    elsewhere = prefix.replace('"$$"', "1")
    gone = subprocess.run(["sh", "-c", f"{elsewhere}touch {marker}"], check=False)
    assert gone.returncode == 126, "a program whose shell is not its parent does not start"
    assert not marker.exists()


def test_terminate_all_returns_with_nothing_left_running_in_the_group(token, monkeypatch):
    monkeypatch.setenv(MARK, token)
    # Everything in the group ignores SIGTERM, so SIGKILL is what ends it, after the grace.
    process = procguard.popen(["sh", "-c", "trap '' TERM; sleep 600 & sleep 600 & wait"])
    deadline = time.monotonic() + 10
    while len(procguard._group_members(process.pid)) < 3 and time.monotonic() < deadline:
        time.sleep(0.02)
    assert len(procguard._group_members(process.pid)) == 3
    procguard.terminate(process, grace=0.2)
    assert procguard._group_members(process.pid) == [], "no process of the group runs when it returns"
    assert marked(token) == []


def test_a_zombie_in_the_group_is_not_a_member_and_does_not_hold_terminate_up(token, monkeypatch):
    monkeypatch.setenv(MARK, token)
    # The leader forks a child that exits at once and never reaps it, and ignores SIGTERM: the child is a zombie of its group
    # until the leader goes. (Where the reaper of orphans does not reap, a zombie outlives its leader the same way.)
    leader = procguard.popen(
        [
            sys.executable,
            "-c",
            "import os, signal, time\n"
            "signal.signal(signal.SIGTERM, signal.SIG_IGN)\n"
            "os.fork() or os._exit(0)\n"
            "time.sleep(600)\n",
        ]
    )

    def zombies() -> list[str]:
        found = []
        for name in os.listdir("/proc"):
            if not name.isdigit():
                continue
            try:
                text = Path(f"/proc/{name}/stat").read_text()
            except OSError:
                continue
            state, parent = text[text.rindex(")") + 2 :].split()[:2]
            if state == "Z" and parent == str(leader.pid):
                found.append(name)
        return found

    deadline = time.monotonic() + 10
    while not zombies() and time.monotonic() < deadline:
        time.sleep(0.02)
    assert zombies(), "the child is a zombie of the leader"
    assert procguard._group_members(leader.pid) == [leader.pid], "the zombie is no member"
    procguard.terminate(leader, grace=0.2)
    assert procguard._group_members(leader.pid) == []
