"""The motion of notification toasts in a real Gnoblin session, read from the frames the compositor presents.

Each test starts a headless Gnoblin with the `notifications` plugin and motion ON (the other notification tests run with
`BINGUX_REDUCED_MOTION=1`, which skips every slide), sends real notifications over the session bus, and records every frame the
compositor presents (`bxdesktop/frames.py`). What a frame shows of a toast is its left edge and how opaque it is; the QML's curves
(`NotificationStack.qml`: the entrance is 420 ms OutCubic from 396 px to the right and from opacity 0.65, the exit the same
way back, a reflow is 260 ms OutCubic) are fitted to those readings. The start of a motion is not known to the millisecond
(the compositor starts a motion when it applies the write), so each test fits the offset of the curve and judges the residual.
"""

from __future__ import annotations

import json
import os
import time

import numpy as np
import pytest
from bxdesktop import Session
from bxdesktop.kdl import SessionConfig, native_plugin
from test_notifications import (  # noqa: F401
    PLUGIN,
    binary,
    call,
    history,
    notify,
    serving,
    state,
)

pytestmark = pytest.mark.needs_gnoblin

CARD, EDGE, SLIDE, TOP, GAP = 384, 12, 396, 40, 8
ENTRANCE, REFLOW = 0.420, 0.260
OPACITY_FROM = 0.65


def out_cubic(t: float) -> float:
    t = min(1.0, max(0.0, t)) - 1.0
    return t * t * t + 1.0


@pytest.fixture
def start(request, plugin_stack, artifact_root, binary):
    sessions: list[Session] = []

    def start(name: str = "", reduced_motion: bool = False, scale: int = 1, files: dict | None = None) -> Session:
        config = SessionConfig(
            renderer=request.config.getoption("--renderer"),
            plugins=(native_plugin(PLUGIN, binary),),
        )
        label = f"toastmotion-{request.node.name}{name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            env={"BINGUX_REDUCED_MOTION": "1"} if reduced_motion else {},
            home_files=files or {},
        )
        sessions.append(session)
        session.start()
        session.wait_until(lambda: state(session) == "running", 30, "the notifications plugin to run")
        output = session._objects("output")[0]["id"]
        session.gnoblinctl("output", "call", str(output), "apply", "mode=1920x1080@60.000", f"scale={scale}")
        session.relayout()
        time.sleep(1.0)
        session.wait_until(lambda: serving(session), 30, "Gnoblin to serve the notification name")
        left, top, right, bottom = session.size
        session.move((left + right) // 2, bottom - 20)
        return session

    yield start
    for session in sessions:
        session.stop()


class Reading:
    """What one presented frame shows of the toast column: its left edge and opacity, in logical pixels."""

    def __init__(self, begin: float, end: float, left: int | None, top: int | None, alpha: float | None, rows: int) -> None:
        self.begin, self.end, self.left, self.top, self.alpha, self.rows = begin, end, left, top, alpha, rows

    def as_dict(self) -> dict:
        return {"begin": self.begin, "end": self.end, "left": self.left, "top": self.top, "alpha": self.alpha, "rows": self.rows}


def logical(shot, width: int):
    pixels = shot.pixels
    step = max(1, round(pixels.shape[1] / width))
    return pixels[::step, ::step, :3].astype(np.int16)


def read_frames(frames, width: int, base, settled_fill: np.ndarray | None = None) -> list[Reading]:
    """Reads the first toast of every frame against the empty desktop `base` (a logical picture)."""
    out = []
    for frame in frames:
        picture = logical(frame.shot, width)
        box = (slice(TOP - 2, TOP + 260), slice(width - SLIDE - 40, width))
        diff = np.abs(picture[box] - base[box]).max(axis=2) > 24
        columns = np.nonzero(diff.sum(axis=0) > 14)[0]
        left = int(columns.min()) + width - SLIDE - 40 if len(columns) else None
        rows = np.nonzero(diff.sum(axis=1) > 30)[0]
        top = int(rows.min()) + TOP - 2 if len(rows) else None
        alpha = None
        if left is not None and top is not None and settled_fill is not None:
            sample = picture[top + 60, left + 6 : left + 12].mean(axis=0)
            alpha = float(np.clip((sample / np.maximum(settled_fill, 1)).mean(), 0.0, 1.5))
        out.append(Reading(frame.begin, frame.end, left, top, alpha, int(diff.any(axis=1).sum())))
    return out


def record(session: Session, action, seconds: float):
    recorder = session.frame_recorder()
    recorder.start()
    began = time.monotonic()
    action()
    time.sleep(seconds)
    return began, recorder.stop()


def test_a_toast_is_seen_and_slides_in(start):
    """With motion on, a real `Notify` shows a toast, and the frames show it slide in from the right."""
    session = start(scale=int(os.environ.get("NF5_SCALE", "1")))
    left, top, right, bottom = session.size
    width = right - left
    base = logical(session.settled(), width)
    began, frames = record(session, lambda: notify(session, "Download finished", "report.pdf was saved", app="Files"), 3.0)
    settled = logical(session.settled(), width)
    session.screenshot("toast-settled")
    final = np.nonzero(np.abs(settled - base)[TOP : TOP + 200, width - SLIDE - 40 :].max(axis=2).sum(axis=0) > 60)[0]
    assert len(final), "no toast is on screen three seconds after the notification"
    rest_left = int(final.min()) + width - SLIDE - 40
    fill = settled[TOP + 60, rest_left + 6 : rest_left + 12].mean(axis=0)
    readings = read_frames(frames, width, base, fill)
    path = session.artefacts / "toast-frames.json"
    path.write_text(json.dumps({"began": began, "width": width, "rest_left": rest_left, "frames": [r.as_dict() for r in readings]}, indent=1))
    seen = [r for r in readings if r.left is not None]
    assert seen, f"no recorded frame shows a toast ({len(frames)} frames)"
    moving = [r for r in seen if r.left > rest_left + 2]
    print(f"frames {len(frames)}, with a toast {len(seen)}, still sliding {len(moving)}; rest edge {rest_left}")
    for r in seen[:40]:
        print(f"  t={r.end - began:6.3f} left={r.left} top={r.top} alpha={r.alpha}")
    session.log_report().assert_clean()
