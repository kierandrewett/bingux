"""The top bar's recording indicator against the capture plugin, in a real Gnoblin session (design/surfaces/capture.md, top-bar.md).

One headless Gnoblin runs the `top-bar` and `bingux-capture` plugins and the real worker. A recording is started with the keyboard;
the bar's right zone is read from screenshots (the indicator is whatever changed in it, found, not assumed), and the capture
plugin's `capture::status` says what the tool holds. The indicator's time counts up, and a press on it stops the recording and saves
the file.
"""

from __future__ import annotations

import json
import time
from pathlib import Path

import numpy as np
import pytest
from bxdesktop import Session
from bxdesktop.kdl import SessionConfig, native_plugin

pytestmark = pytest.mark.needs_gnoblin

BAR = 32


@pytest.fixture
def binaries(plugin_stack):
    bar = plugin_stack.shell_plugin("bingux-shell-top-bar")
    capture = plugin_stack.shell_plugin("bingux-shell-capture")
    client = plugin_stack.shell_binary("bingux-shell-client")
    if bar is None or capture is None or client is None:
        pytest.skip(
            "the top bar, the capture plugin and bingux-shell-client are not built: `cargo build --manifest-path shell/Cargo.toml`"
        )
    return bar, capture, client


def start_session(request, plugin_stack, artifact_root, binaries, programs=None):
    bar, capture, client = binaries
    label = f"capture-indicator-{request.node.name}"
    started = Session(
        plugin_stack,
        artifact_root / label,
        name=label,
        gpu=request.config.getoption("--gpu"),
        desktop="plugins",
        config=SessionConfig(
            renderer=request.config.getoption("--renderer"),
            plugins=(native_plugin("top-bar", bar), native_plugin("bingux-capture", capture)),
        ),
        services=(),
        env={"BINGUX_SHELL_CLIENT": str(client), "BINGUX_CAPTURE_SETTINGS_PATH": "/tmp/capture.ini"},
        programs=programs or {},
    )
    started.start()
    started.wait_until(lambda: plugin_state(started, "top-bar") == "running", 30, "the top bar")
    started.wait_until(lambda: plugin_state(started, "bingux-capture") == "running", 30, "the capture plugin")
    output = started._objects("output")[0]["id"]
    started.gnoblinctl("output", "call", str(output), "apply", "mode=1920x1080@60.000", "scale=1")
    started.relayout()
    time.sleep(1.5)
    return started


@pytest.fixture
def session(request, plugin_stack, artifact_root, binaries):
    started = start_session(request, plugin_stack, artifact_root, binaries)
    yield started
    started.stop()
    started.assert_ended()


# A stand-in for the program that cuts the end of a recording, which the worker offers the trim for when it finds one: it writes
# what it was asked to /tmp/ffmpeg.args and copies the recording unchanged.
FFMPEG = """#!/bin/sh
echo "$@" >> /tmp/ffmpeg.args
previous=""
for argument in "$@"; do
    [ "$previous" = "-i" ] && input="$argument"
    previous="$argument"
    output="$argument"
done
cp "$input" "$output"
"""


@pytest.fixture
def trimming_session(request, plugin_stack, artifact_root, binaries):
    started = start_session(request, plugin_stack, artifact_root, binaries, programs={"ffmpeg": FFMPEG})
    yield started
    started.stop()
    started.assert_ended()


def plugin_state(session: Session, name: str) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == name), {}).get("state")


def status(session: Session) -> dict:
    answer = session.gnoblinctl("--json", "plugin", "call", "capture::status").strip()

    def find(value):
        if isinstance(value, str):
            try:
                return find(json.loads(value))
            except ValueError:
                return None
        if isinstance(value, dict):
            if "opened" in value:
                return value
            for inner in value.values():
                found = find(inner)
                if found is not None:
                    return found
        return None

    found = find(answer)
    assert found is not None, answer
    return found


def wait_phase(session: Session, wanted: tuple[str, ...], timeout: float) -> dict:
    """Waits for one of the tool's phases; a failure or a timeout says what the tool held."""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        now = status(session)
        if now["state"] in wanted:
            return now
        if now["state"] == "error":
            raise AssertionError(f"the capture failed: {now['result']!r}")
        time.sleep(0.25)
    raise AssertionError(f"the tool did not reach {wanted} in {timeout:.0f} s: {status(session)}")


def bar_strip(session: Session) -> np.ndarray:
    return session.capture().pixels[:BAR, :, :3].astype(int)


def red_columns(strip: np.ndarray) -> tuple[int, int] | None:
    """The columns of the recording indicator: its fill is a strong red, which nothing else in the bar is."""
    red = (strip[..., 0] > 150) & (strip[..., 1] < 90) & (strip[..., 2] < 90)
    columns = np.where(red.sum(axis=0) >= 8)[0]
    if columns.size == 0:
        return None
    return int(columns.min()), int(columns.max()) + 1


def test_a_recording_shows_in_the_bar_counts_up_and_a_press_on_it_stops_and_saves(session):
    assert red_columns(bar_strip(session)) is None, "no indicator before a capture"
    session.gnoblinctl(
        "plugin", "call", "capture::configure",
        json.dumps({"kind": "recording", "target": "screen", "directory": "/tmp/clips", "fps": 15, "maxHeight": 720, "copy": False}),
    )  # fmt: skip
    session.key("Alt_L", "s", settle=0.3)
    session.wait_until(
        lambda: status(session)["opened"] and status(session)["picture"], 20, "the selector over its picture"
    )
    time.sleep(1.0)
    session.key("Return", settle=0.5)
    wait_phase(session, ("recording",), 60)
    time.sleep(2.2)
    first = session.screenshot("recording-1").pixels[:BAR, :, :3].astype(int)
    columns = red_columns(first)
    assert columns is not None, "the bar shows the indicator"
    assert columns[0] > 960, f"in the right zone: {columns}"
    time.sleep(2.2)
    second = session.screenshot("recording-2").pixels[:BAR, :, :3].astype(int)
    assert np.abs(first[:, columns[0] : columns[1]] - second[:, columns[0] : columns[1]]).max() > 12, (
        "the time counts up"
    )
    # A press on the indicator stops the recording.
    session.click((columns[0] + columns[1]) // 2, BAR // 2, settle=0.5)
    wait_phase(session, ("finalizing", "saved"), 30)
    wait_phase(session, ("saved",), 60)
    saved = Path(status(session)["saved"])
    video = session.root / "tmp" / "clips" / saved.name
    assert video.read_bytes()[4:8] == b"ftyp", "an MP4 file"
    time.sleep(1.0)
    assert red_columns(bar_strip(session)) is None, "the indicator is gone"


def test_a_stop_after_resting_on_the_indicator_trims_the_recording_to_the_hover(trimming_session):
    session = trimming_session
    assert status(session)["cleanStop"], "the worker found a program to cut with"
    session.gnoblinctl(
        "plugin", "call", "capture::configure",
        json.dumps({"kind": "recording", "target": "screen", "directory": "/tmp/clips", "fps": 15, "maxHeight": 720, "copy": False}),
    )  # fmt: skip
    session.key("Alt_L", "s", settle=0.3)
    session.wait_until(
        lambda: status(session)["opened"] and status(session)["picture"], 20, "the selector over its picture"
    )
    time.sleep(1.0)
    session.key("Return", settle=0.5)
    wait_phase(session, ("recording",), 60)
    time.sleep(2.2)
    columns = red_columns(bar_strip(session))
    assert columns is not None, "the bar shows the indicator"
    x = (columns[0] + columns[1]) // 2
    before = time.time()
    session.move(x, BAR // 2)
    after = time.time()
    time.sleep(3.0)  # the recording goes on under the resting pointer
    session.click(settle=0.5)
    wait_phase(session, ("saved",), 90)
    started = status(session)["started"]
    arguments = (session.root / "tmp" / "ffmpeg.args").read_text().split()
    cut = float(arguments[arguments.index("-t") + 1])
    assert before - started - 0.5 <= cut <= after - started + 0.5, (
        f"the recording is cut where the pointer came onto the indicator ({before - started:.2f} to {after - started:.2f} s), not "
        f"where it was pressed ({cut:.2f} s)"
    )
