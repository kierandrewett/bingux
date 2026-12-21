"""A session ends every process it started, however the test left them, and reports a process that would not end.

The not-responding tests stop a client with SIGSTOP. A client is started through `nsenter`, which copies a stop of its
child onto itself: a stopped client leaves a stopped `nsenter` too, and that holds its SIGTERM pending and never reaps
its dead child. The session's init then waits for that zombie for ever, so the PID namespace never ends. These tests
stop clients the same way and check that nothing is left, and that a program which ignores SIGTERM is still killed,
reported, and fails the test that left it.
"""

from __future__ import annotations

import time
from pathlib import Path

import pytest
from bxdesktop import Session
from bxdesktop import session as session_module
from bxdesktop.session import process_alive, processes_in_namespace

pytestmark = pytest.mark.needs_gnoblin

# Stops itself, as a client that hangs does; only SIGCONT or SIGKILL moves it.
STOPS_ITSELF = "import os, signal, time; os.kill(os.getpid(), signal.SIGSTOP); time.sleep(600)"
# Ignores SIGTERM, starts a daemon that does too (it leaves the client's process tree), and waits.
IGNORES_TERM = """
import os, signal, time
signal.signal(signal.SIGTERM, signal.SIG_IGN)
if os.fork() == 0:
    os.setsid()
    if os.fork() == 0:
        time.sleep(600)
    os._exit(0)
time.sleep(600)
"""


@pytest.fixture
def make_session(plugin_stack, artifact_root, monkeypatch):
    """A session with no shell and no services, stopped at the end whatever the test did. A short grace keeps the tests quick."""
    monkeypatch.setattr(session_module, "STOP_GRACE", 4.0)
    sessions: list[Session] = []

    def make(name: str) -> Session:
        session = Session(plugin_stack, artifact_root / name, name=name, desktop="plugins", services=())
        sessions.append(session)
        return session.start()

    yield make
    for session in sessions:
        session.stop()


def describe(pid: int) -> str:
    return session_module.describe_process(pid)


def python(code: str) -> list[str]:
    return ["python3", "-c", code]


def wait_stopped(pids, what: str, timeout: float = 10.0) -> None:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        states = [Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()[0] for pid in pids]
        if all(state == "T" for state in states):
            return
        time.sleep(0.05)
    raise AssertionError(f"{what} did not stop")


def test_a_stopped_client_is_woken_and_ended_at_stop(make_session):
    session = make_session("teardown-stopped")
    client = session.spawn(python(STOPS_ITSELF))
    host = client.host_tree()
    wait_stopped(host, "the client and its nsenter")
    namespace = session.namespaces["pid"]

    session.stop()

    assert session.leftover == [], session.leftover_report
    session.assert_ended()
    assert client.process.poll() is not None, "the nsenter of a stopped client was reaped"
    assert not [pid for pid in host if process_alive(pid)]
    assert processes_in_namespace(namespace) == []


def test_reset_ends_a_stopped_client(make_session):
    session = make_session("teardown-reset")
    client = session.spawn(python(STOPS_ITSELF))
    host = client.host_tree()
    wait_stopped(host, "the client and its nsenter")

    session.reset()

    assert client.process.poll() is not None, "reset left the stopped client's nsenter running"
    assert not [pid for pid in host if process_alive(pid)], "reset left the stopped client running"
    session.stop()
    assert session.leftover == [], session.leftover_report


def test_a_client_stopped_from_inside_the_session_is_ended(make_session):
    """`kill -STOP` run in the session, as the not-responding tests do to a window's program."""
    session = make_session("teardown-stopped-inside")
    client = session.spawn(["sh", "-c", "echo $$ >/tmp/client.pid; exec sleep 600"])
    pidfile = session.root / "tmp" / "client.pid"
    session.wait_until(pidfile.exists, 10, "the client to write its PID")
    session.run(["kill", "-STOP", pidfile.read_text().strip()])
    host = client.host_tree()
    wait_stopped(host, "the client and its nsenter")

    session.stop()

    assert session.leftover == [], session.leftover_report
    assert client.process.poll() is not None


def test_a_stopped_daemon_outside_every_client_tree_is_ended(make_session):
    """A daemon that left the client's process tree is stopped by the test and forgotten; only the namespace knows it."""
    session = make_session("teardown-stopped-daemon")
    session.run(["sh", "-c", "setsid sh -c 'echo $$ >/tmp/daemon.pid; kill -STOP $$; sleep 600' >/dev/null 2>&1 &"])
    pidfile = session.root / "tmp" / "daemon.pid"
    session.wait_until(pidfile.exists, 10, "the daemon to write its PID")
    session.wait_until(
        lambda: any(
            Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()[0] == "T"
            for pid in processes_in_namespace(session.namespaces["pid"])
        ),
        10,
        "the daemon to stop",
    )

    session.stop()

    assert session.leftover == [], session.leftover_report


def test_a_program_that_ignores_sigterm_is_killed_reported_and_fails_the_test(make_session):
    session = make_session("teardown-ignores-term")
    client = session.spawn(python(IGNORES_TERM))
    session.wait_until(
        lambda: len([p for p in processes_in_namespace(session.namespaces["pid"]) if "python3" in describe(p)]) >= 2,
        10,
        "the client and its daemon",
    )
    namespace = session.namespaces["pid"]
    started = time.monotonic()

    session.stop()

    assert time.monotonic() - started < session_module.STOP_GRACE + 15, "the stop was not bounded"
    assert processes_in_namespace(namespace) == [], "the session's processes were killed"
    assert client.process.poll() is not None
    assert len(session.leftover) == 2, session.leftover_report
    assert all("python3" in line and "did not end when asked" in line for line in session.leftover_report)
    with pytest.raises(AssertionError, match="processes left in the session's PID namespace"):
        session.assert_ended()


def test_reset_reports_a_client_that_ignores_sigterm(make_session):
    session = make_session("teardown-reset-ignores-term")
    client = session.spawn(python(IGNORES_TERM))
    session.wait_until(
        lambda: len([p for p in processes_in_namespace(session.namespaces["pid"]) if "python3" in describe(p)]) >= 2,
        10,
        "the client and its daemon",
    )

    session.reset()

    assert client.process.poll() is not None
    session.stop()
    assert session.leftover, "a client that ignored SIGTERM through a reset fails the test that started it"
    assert any("python3" in line for line in session.leftover_report)
