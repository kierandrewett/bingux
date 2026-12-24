"""Typed text reaches a client exactly as the test sent it, however busy the machine is; a held key repeats only in a session that asks.

Two kinds of program repeat a held key. A client that follows `wl_keyboard.repeat_info` (the compositor says 200 ms of delay and then
40 a second) repeats it itself: the compositor sends one press and one release. The shell host repeats a held key on a clock of its
own, after 500 ms, whatever the compositor says. `wtype` sends a key's press, waits for the compositor, and then sends its release,
so on a machine with more runnable processes than CPUs the key is down for as long as that wait and either kind of program repeats
it: a test that types finds letters repeated in its text. `Session.type` writes each key's press and release together, and the
harness writes `input { keyboard { repeat false } }` into the config of every session (`SessionConfig.key_repeat`), so a client that
follows the compositor is told not to repeat. The last test is the one place that wants the repeat, and says so.
"""

from __future__ import annotations

import os
import time

import pytest
from bxdesktop import Session
from bxdesktop.kdl import SessionConfig
from bxdesktop.load import CpuLoad

pytestmark = pytest.mark.needs_gnoblin

# Letters that doubled are visible in: runs of the same letter, and words with none.
TEXT = "bbbb aaaa the quick brown fox jumps over the lazy dog eeee oooo 0123456789 ttt lll mmm"
# Capitals and marks need Shift, which is held around a run of them.
MIXED = "Hello, World! (#42) a-b_c=d+e [x] {y} \"q\" 'r' <s> ?t ~u `v` |w \\z; :colon /slash MMM"
ROUNDS = 3


@pytest.fixture
def terminal(request, plugin_stack, artifact_root):
    """`start(key_repeat=False)`: a session with a terminal that writes what it is typed to `/tmp/typed.txt`, with the keyboard."""
    sessions: list[Session] = []

    def start(key_repeat: bool = False):
        label = f"typing-{request.node.name}"
        config = SessionConfig(renderer=request.config.getoption("--renderer"), key_repeat=key_repeat)
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
        )
        sessions.append(session)
        session.start()
        client = session.launch(["foot", "sh", "-c", "cat > /tmp/typed.txt"], title="foot")
        session.wait_focused(client)
        return session, client

    yield start
    for session in sessions:
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


def typed(session: Session, client) -> str:
    """End the terminal's input and read what it wrote."""
    session.key("Control_L", "d")
    session.wait_until(lambda: client.process.poll() is not None, 20, "the terminal to exit")
    return session.run(["cat", "/tmp/typed.txt"]).stdout


def hold_b(session: Session, seconds: float) -> None:
    session.key_down("b", settle=0.0)
    time.sleep(seconds)
    session.key_up("b", settle=0.3)
    session.key("Return")


def test_text_typed_on_a_busy_machine_arrives_exactly(terminal):
    session, client = terminal()
    with CpuLoad(burners=2 * (os.cpu_count() or 4)):
        for _ in range(ROUNDS):
            session.type(TEXT + "\n", settle=0.05)
        session.type(MIXED + "\n", settle=0.05)
    assert typed(session, client) == (TEXT + "\n") * ROUNDS + MIXED + "\n"


def test_a_key_held_for_a_second_is_typed_once_unless_the_session_repeats_keys(terminal):
    session, client = terminal()
    hold_b(session, 1.0)
    assert typed(session, client) == "b\n"


def test_a_key_held_for_a_second_repeats_in_a_session_that_asks_for_the_repeat(terminal):
    session, client = terminal(key_repeat=True)
    hold_b(session, 1.0)
    # 200 ms of delay, then 40 a second: about 32 in the second, and far fewer on a slow machine, still more than a few.
    assert typed(session, client).count("b") >= 8
