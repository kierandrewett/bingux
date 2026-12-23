"""`bingux-statusd` in a real Gnoblin session (services/statusd/README.md).

The daemon runs next to the compositor and talks to it only through `gnoblinctl`: the session object's lock signals and the
list of outputs. Nothing in a session of this Gnoblin serves the socket the daemon used to subscribe to, so the daemon has to run
without logging a failure, and the volume card has to be asked for on the outputs the compositor really has.

The audio server is a fake `pactl` that serves a scripted state and announces each change, as the daemon's own test does
(`tests/audio-osd-feedback.py`); the compositor is the real one.
"""

from __future__ import annotations

import json
import os
import socket
import stat
import time

import pytest
from bxdesktop import Session
from bxdesktop.kdl import SessionConfig

pytestmark = pytest.mark.needs_gnoblin

FAKE_PACTL = r"""#!/usr/bin/env python3
import json, os, sys, time

state_path = os.environ["FAKE_PACTL_STATE"]
args = sys.argv[1:]


def load():
    with open(state_path) as handle:
        return json.load(handle)


if args == ["subscribe"]:
    last = os.stat(state_path).st_mtime_ns
    while True:
        current = os.stat(state_path).st_mtime_ns
        if current != last:
            last = current
            print("Event 'change' on sink #7", flush=True)
        time.sleep(0.02)
elif args == ["-f", "json", "info"]:
    state = load()
    print(json.dumps({"default_sink_name": state["sink"], "default_source_name": ""}))
elif args == ["-f", "json", "list", "sinks"]:
    print(json.dumps(load()["sinks"]))
elif args in (["-f", "json", "list", "sources"], ["-f", "json", "list", "source-outputs"]):
    print("[]")
else:
    sys.exit("unexpected pactl arguments: %r" % args)
"""

SINK = "alsa_output.speakers"


def sink(percent: int) -> list[dict]:
    raw = round(65536 * percent / 100)
    return [
        {
            "name": SINK,
            "description": "Speakers",
            "mute": False,
            "volume": {"front-left": {"value": raw}, "front-right": {"value": raw}},
        }
    ]


def write_state(path, percent: int) -> None:
    temporary = path.with_suffix(".tmp")
    temporary.write_text(json.dumps({"sink": SINK, "sinks": sink(percent)}))
    os.replace(temporary, path)


def fake_program(session: Session, name: str, body: str) -> None:
    program = session.root / "tmp" / "bin" / name
    program.parent.mkdir(parents=True, exist_ok=True)
    program.write_text(body)
    program.chmod(program.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


@pytest.fixture
def statusd(request, plugin_stack, artifact_root):
    binary = plugin_stack.binary("bingux-statusd")
    if binary is None:
        pytest.skip("bingux-statusd is not built: set BINGUX_STATUSD_BIN")
    session = Session(
        plugin_stack,
        artifact_root / "statusd",
        name="statusd",
        gpu=request.config.getoption("--gpu"),
        desktop="plugins",
        config=SessionConfig(renderer=request.config.getoption("--renderer"), plugins=()),
        services=(),
        home_files={},
    )
    session.start()
    # The session's /tmp is `session.root / "tmp"`: the fake audio server and the daemon's data directory live there.
    state = session.root / "tmp" / "audio.json"
    write_state(state, 30)
    (session.root / "tmp" / "data" / "bingux").mkdir(parents=True)
    fake_program(session, "pactl", FAKE_PACTL)
    client = session.spawn(
        [str(binary)],
        name="bingux-statusd",
        env={"FAKE_PACTL_STATE": "/tmp/audio.json", "XDG_DATA_HOME": "/tmp/data"},
    )
    yield session, client, state
    session.stop()
    session.assert_ended()


def read_record(connection: socket.socket, timeout: float) -> dict:
    connection.settimeout(timeout)
    pending = b""
    while b"\n" not in pending:
        chunk = connection.recv(4096)
        if not chunk:
            raise AssertionError("the OSD socket closed")
        pending += chunk
    return json.loads(pending.split(b"\n", 1)[0])


def test_statusd_runs_in_a_session_without_logging_a_compositor_failure_and_names_the_real_outputs(statusd):
    session, client, state = statusd
    socket_path = session.root / "run" / "bingux" / "osd-v2.sock"
    session.wait_until(socket_path.exists, 30, "the daemon's OSD socket")
    outputs = [output["name"] for output in session._objects("output") if output.get("enabled", True)]
    assert outputs, "the session has an output"

    # The old subscription retried every 5 s with an error each time: watch for longer than two rounds of it, with the daemon's
    # watch of the session's signals up, and ask for a volume card while it does.
    session.wait_until(
        lambda: session.run(["pgrep", "-f", "gnoblinctl --json session watch"], check=False).returncode == 0,
        30,
        "the daemon to watch the session's signals",
    )
    time.sleep(1.0)
    connection = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    connection.connect(str(socket_path))
    with connection:
        write_state(state, 45)
        record = read_record(connection, 15)
        assert record["type"] == "osd" and record["protocolVersion"] == 2, record
        assert record["outputNames"] == [outputs[0]], f"the card is for the session's output {outputs[0]}: {record}"
        assert record["monitorIndex"] == 0
        assert record["label"] == "Speakers" and abs(record["level"] - 0.45) < 0.001, record
        time.sleep(12)
        write_state(state, 60)
        assert read_record(connection, 15)["level"] > 0.59, "the daemon still answers after twelve quiet seconds"

    log = client.log.read_text(errors="replace")
    # The data usage recorder has a log of its own and needs `nmcli` and a network, which a session does not have.
    lines = [line for line in log.splitlines() if line.strip() and not line.startswith("[bingux-data-usage]")]
    print("bingux-statusd log:\n" + log)
    assert lines == [
        "[bingux-statusd] data usage recorder started",
        "[bingux-statusd] metrics socket ready",
        "[bingux-statusd] OSD socket ready",
    ], f"the daemon logged more than its start-up:\n{log}"
    assert client.process.poll() is None, "the daemon is still running"
