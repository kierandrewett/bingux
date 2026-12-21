"""The signals a teardown sends: a stopped process takes SIGTERM only after SIGCONT."""

import subprocess
import sys
import time

import pytest
from bxdesktop.session import describe_process, process_alive, signal_processes, wake_and_terminate

pytestmark = pytest.mark.fast

STOPS_ITSELF = "import os, signal, time; os.kill(os.getpid(), signal.SIGSTOP); time.sleep(60)"


def stopped_process() -> subprocess.Popen:
    process = subprocess.Popen([sys.executable, "-c", STOPS_ITSELF])
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        if open(f"/proc/{process.pid}/stat").read().rsplit(")", 1)[1].split()[0] == "T":
            return process
        time.sleep(0.02)
    process.kill()
    raise AssertionError("the process did not stop")


def test_sigterm_alone_does_not_end_a_stopped_process():
    process = stopped_process()
    try:
        signal_processes([process.pid], 15)
        time.sleep(0.3)
        assert process.poll() is None
    finally:
        process.kill()
        process.wait()


def test_wake_and_terminate_ends_a_stopped_process():
    process = stopped_process()
    try:
        wake_and_terminate([process.pid])
        assert process.wait(10) == -15
    finally:
        if process.poll() is None:
            process.kill()
            process.wait()


def test_signalling_a_process_that_is_gone_is_not_an_error():
    process = subprocess.Popen([sys.executable, "-c", "pass"])
    process.wait()
    signal_processes([process.pid], 9)
    assert not process_alive(process.pid)
    assert describe_process(process.pid) == f"{process.pid} (gone)"


def test_a_process_is_described_by_its_name_and_command():
    process = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(60)"])
    try:
        line = describe_process(process.pid)
        assert line.startswith(f"{process.pid} ") and "time.sleep(60)" in line
    finally:
        process.kill()
        process.wait()
