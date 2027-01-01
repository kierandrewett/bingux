"""Every process the harness starts dies with the test that started it.

A load generator or a fixture that outlives its test keeps using the CPU of the machine, and the tests that run after it
measure that. Three layers end them, from the common case to the one nothing in Python can handle:

* the code that started a process stops it in a `finally` (`terminate`, `terminate_all`);
* every process started through [`popen`] is on a list that `atexit` walks, so a test run that ends by an exception or by
  `sys.exit` ends them too;
* each process asks the kernel to kill it when its parent dies (`prctl(PR_SET_PDEATHSIG, SIGKILL)` in the child, before the
  program starts), so a pytest killed by `SIGKILL` or by a timeout takes them down. That is the only layer that survives a kill.

A process started by [`popen`] is also the leader of its own session and process group (the group's id is its PID), so
`terminate` signals the program and everything it started, such as the `dd` of a shell loop.

`PR_SET_PDEATHSIG` follows the *thread* that started the child, not the process: a child started from a thread that then ends is
killed with it. The harness starts its processes from the main thread of the test run; a helper that starts one from a worker
thread keeps that thread alive for as long as the process must run. The setting is cleared in a child's own children, so a program
that must not leave a grandchild behind (a shell loop that runs `dd`) starts it through [`DIE_WITH_PARENT_PREFIX`].
"""

from __future__ import annotations

import atexit
import ctypes
import os
import shutil
import signal
import subprocess
import time
from collections.abc import Callable, Iterable, Sequence
from typing import Any

PR_SET_PDEATHSIG = 1

_libc = ctypes.CDLL(None, use_errno=True)
_prctl = _libc.prctl
_prctl.argtypes = [ctypes.c_int, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_ulong]
_prctl.restype = ctypes.c_int

# A command prefix that makes the program it starts die with the shell that runs it: a shell loop writes it before the `dd` it
# runs, so the kernel ends that `dd` when the shell dies. (`PR_SET_PDEATHSIG` is not inherited across a fork.) The shell is the
# program's parent, so the prefix is used as a simple command of that shell's own script, where `$$` is the shell.
#
# `setpriv --pdeathsig KILL` alone is not enough: a parent that died before `setpriv` ran its `prctl` never sends the signal, and the
# program lives on for ever as a child of init (seen under load: a `sleep 600` left behind by a killed test process). So `setpriv`
# starts a `sh` that, once the signal is set, checks that its parent is still the shell (`$PPID` is `$$` of the shell, which is
# passed as `$0`) and only then runs the program. A dead parent leaves `$PPID` as init or the reaper, never the shell.
# Empty where util-linux's `setpriv` is not installed.
DIE_WITH_PARENT_PREFIX = (
    """setpriv --pdeathsig KILL sh -c '[ "$PPID" = "$0" ] || exit 126; exec "$@"' "$$" """
    if shutil.which("setpriv")
    else ""
)

# Started and not yet stopped, by PID. The `atexit` hook ends what is left.
_live: dict[int, subprocess.Popen] = {}


def die_with_parent() -> Callable[[], None]:
    """A `preexec_fn` that makes the child take SIGKILL when its parent (the process that calls this) dies.

    The parent is read here, in the parent. The hook runs in the child between fork and exec: it sets the signal, then checks that
    the parent is still the process that forked it, since a parent that died before the call would never send it.
    """
    parent = os.getpid()

    def hook() -> None:
        if _prctl(PR_SET_PDEATHSIG, signal.SIGKILL, 0, 0, 0) != 0:
            os._exit(126)
        if os.getppid() != parent:
            os._exit(126)

    return hook


class GuardedPopen(subprocess.Popen):
    """A `Popen` that knows whether it leads its own process group: a reaped leader cannot be asked."""

    own_group: bool = False


def popen(argv: Sequence[str | os.PathLike[str]], *, own_group: bool = True, **kwargs: Any) -> GuardedPopen:
    """`subprocess.Popen` for a process that must not outlive the test.

    The child dies when this process does (see the module's documentation) and is on the list `atexit` ends. With `own_group`
    (the default) it leads a new session and process group, so [`terminate`] reaches what it starts; a program that has to stay in
    the caller's group, such as one that reads the terminal, passes `own_group=False`.
    """
    if "preexec_fn" in kwargs or "start_new_session" in kwargs:
        raise TypeError("procguard.popen sets preexec_fn and start_new_session itself")
    _forget_the_ended()
    process = GuardedPopen(argv, preexec_fn=die_with_parent(), start_new_session=own_group, **kwargs)
    process.own_group = own_group
    _live[process.pid] = process
    return process


def _forget_the_ended() -> None:
    """Drop the processes that have been reaped from the list: their PIDs may be someone else's by now."""
    for pid in [pid for pid, process in _live.items() if process.poll() is not None]:
        del _live[pid]


def _signal_group(process: subprocess.Popen, signum: int) -> None:
    """Signal the process's group when it leads one, else the process alone. A group or process that is gone is not an error."""
    try:
        if getattr(process, "own_group", False):
            os.killpg(process.pid, signum)
        elif process.poll() is None:
            os.kill(process.pid, signum)
    except (ProcessLookupError, PermissionError):
        pass


def _group_members(pgid: int) -> list[int]:
    """The processes of process group `pgid` that are not zombies. A zombie runs nothing and only waits to be reaped: where the
    reaper of orphans does not reap (some containers), waiting for it to go would take the whole grace for nothing."""
    found = []
    for name in os.listdir("/proc"):
        if not name.isdigit():
            continue
        try:
            with open(f"/proc/{name}/stat", encoding="utf-8", errors="replace") as stat:
                text = stat.read()
        except OSError:  # gone since the listing
            continue
        # After the command's closing parenthesis: the state, the parent and the group.
        state, _parent, group = text[text.rindex(")") + 2 :].split()[:3]
        if group == str(pgid) and state != "Z":
            found.append(int(name))
    return found


def _alive(process: subprocess.Popen) -> bool:
    """Whether the process, or anything left in its group, still runs."""
    if getattr(process, "own_group", False):
        return process.poll() is None or bool(_group_members(process.pid))
    return process.poll() is None


def _group_has_members(process: subprocess.Popen) -> bool:
    """Whether anything runs in the process group the process led."""
    return bool(getattr(process, "own_group", False)) and bool(_group_members(process.pid))


def terminate_all(processes: Iterable[subprocess.Popen], grace: float = 5.0) -> None:
    """Stop each process and what it started: SIGTERM to all of them first, a wait of up to `grace` seconds for the groups to empty,
    then SIGKILL for what is left. Every process is reaped, and a process already gone is fine."""
    processes = list(processes)
    for process in processes:
        _signal_group(process, signal.SIGCONT)
        _signal_group(process, signal.SIGTERM)
    deadline = time.monotonic() + grace
    for process in processes:
        remaining = max(0.0, deadline - time.monotonic())
        try:
            process.wait(remaining)
        except subprocess.TimeoutExpired:
            pass
    while time.monotonic() < deadline and any(_alive(p) for p in processes):
        time.sleep(0.02)
    for process in processes:
        if _alive(process):
            _signal_group(process, signal.SIGKILL)
    for process in processes:
        try:
            process.wait(5)
        except subprocess.TimeoutExpired:  # unreachable after SIGKILL; never hang a teardown on it
            pass
        _live.pop(process.pid, None)
    # Reaping the leader does not end the rest of its group: a process that has been sent SIGKILL dies when it next runs, which on a
    # busy machine can be a moment later, so a caller that looks right after this returns would still find it. The group's last member
    # is gone once the kernel has no process left in it.
    deadline = time.monotonic() + 5.0
    while time.monotonic() < deadline and any(_group_has_members(p) for p in processes):
        time.sleep(0.005)


def terminate(process: subprocess.Popen, grace: float = 5.0) -> None:
    """[`terminate_all`] for one process."""
    terminate_all([process], grace)


def live() -> list[subprocess.Popen]:
    """The processes started through [`popen`] that have not ended or been stopped."""
    _forget_the_ended()
    return list(_live.values())


@atexit.register
def _end_what_is_left() -> None:
    terminate_all(live(), grace=2.0)
