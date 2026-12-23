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


@pytest.fixture
def session(request, plugin_stack, artifact_root, binaries):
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
    )
    started.start()
    started.wait_until(lambda: plugin_state(started, "top-bar") == "running", 30, "the top bar")
    started.wait_until(lambda: plugin_state(started, "bingux-capture") == "running", 30, "the capture plugin")
    output = started._objects("output")[0]["id"]
    started.gnoblinctl("output", "call", str(output), "apply", "mode=1920x1080@60.000", "scale=1")
    started.relayout()
    time.sleep(1.5)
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


def bar_strip(session: Session) -> np.ndarray:
    return session.capture().pixels[:BAR, :, :3].astype(int)


def changed_box(before: np.ndarray, after: np.ndarray, tolerance: int = 12):
    difference = np.abs(before - after).max(axis=-1) > tolerance
    rows, columns = np.where(difference)
    if rows.size == 0:
        return None
    return int(columns.min()), int(rows.min()), int(columns.max()) + 1, int(rows.max()) + 1


def test_a_recording_shows_in_the_bar_counts_up_and_a_press_on_it_stops_and_saves(session):
    blank = bar_strip(session)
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
    session.wait_until(lambda: status(session)["state"] == "recording", 60, "the recording to start")
    time.sleep(2.2)
    first = session.screenshot("recording-1").pixels[:BAR, :, :3].astype(int)
    box = changed_box(blank, first)
    assert box is not None, "the bar shows the indicator"
    assert box[0] > 960, f"in the right zone: {box}"
    time.sleep(2.2)
    second = session.screenshot("recording-2").pixels[:BAR, :, :3].astype(int)
    assert changed_box(first, second) is not None, "the time counts up"
    # A press on the indicator stops the recording.
    x, y = (box[0] + box[2]) // 2, BAR // 2
    session.click(x, y, settle=0.5)
    session.wait_until(lambda: status(session)["state"] in ("finalizing", "saved"), 30, "the stop")
    session.wait_until(lambda: status(session)["state"] == "saved", 60, "the recording to be saved")
    saved = Path(status(session)["saved"])
    video = session.root / "tmp" / "clips" / saved.name
    assert video.read_bytes()[4:8] == b"ftyp", "an MP4 file"
    time.sleep(1.0)
    after = bar_strip(session)
    assert np.abs(after[:, box[0] : box[2]] - blank[:, box[0] : box[2]]).max() <= 12, "the indicator is gone"
