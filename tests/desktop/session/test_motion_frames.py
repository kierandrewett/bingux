"""How a motion runs, in numbers: the pictures a plugin writes, the frames the compositor presents and the steps of the animation clock,
for the calendar's month switch, the Control Centre opening and a notification's toast.

Nothing here judges: each scenario writes `motion-<scenario>.json` to the session's artefacts and prints it, so a change to the
animation clock or to how the host paces its frames can be set beside the numbers before it. What a scenario records, between the
moment a test triggers a motion and a second after it:

- `writes`: the pictures the host wrote (`shell-write`), the gaps between them, the time each took to paint and the pixels each changed;
- `presented`: the frames the compositor presented (`frame-probe`) and the gaps between them;
- `ticks`: the steps of the animation clock of every process (`anim`), the wall time between them, what they counted and the
  clock's rate against the wall clock.

Run with `BINGUX_FRAME_PROBE=1 BINGUX_ANIM_PROBE=1` (and `BINGUX_SHELL_TIMING=1`, which a session sets), on `--renderer
software|gles`. `BINGUX_MOTION_SCALE` sets the output's scale (1 by default).
"""

from __future__ import annotations

import json
import os
import time

import pytest
from bxdesktop import Session, motion
from bxdesktop.kdl import SessionConfig
from bxdesktop.session import ANIM_LOG

# The sessions are the other modules' own, started the way their tests start them.
from test_control_centre import (  # noqa: F401
    bar_library,
    control_centre_library,
    peer_library,
    request,
)
from test_control_centre import start as control_centre_start  # noqa: F401
from test_notifications import binary, emitter, notify  # noqa: F401
from test_notifications import start as notifications_start  # noqa: F401
from test_top_bar import binaries, calendar_box, centre, gone, open_popup  # noqa: F401
from test_top_bar import start as top_bar_start  # noqa: F401

pytestmark = pytest.mark.needs_gnoblin

SCALE = float(os.environ.get("BINGUX_MOTION_SCALE", "1"))
# How long a motion is followed after the request that starts it.
FOLLOW_S = 1.0


@pytest.fixture(autouse=True)
def probed():
    if os.environ.get("BINGUX_FRAME_PROBE") != "1" or os.environ.get("BINGUX_ANIM_PROBE") != "1":
        pytest.skip(
            "BINGUX_FRAME_PROBE=1 and BINGUX_ANIM_PROBE=1 make the session log presented frames and animation steps"
        )


def at_scale(session: Session) -> None:
    if SCALE == 1:
        return
    output = session._objects("output")[0]["id"]
    session.gnoblinctl("output", "call", str(output), "apply", f"scale={SCALE}")
    time.sleep(1.0)
    session.relayout()


def log_lines(session: Session) -> list[str]:
    lines = session.gnoblinctl("log", "--limit", "1000000", check=False, timeout=120).splitlines()
    anim = session.root / "tmp" / ANIM_LOG
    if anim.is_file():
        lines += anim.read_text().splitlines()
    return lines


def report(session: Session, name: str, moments: list[float], extra: dict | None = None) -> dict:
    """Reads the logs once the scenario is over: one summary for each moment, and one for all of them together."""
    lines = log_lines(session)
    written, presented, stepped = motion.writes(lines), motion.frames(lines), motion.steps(lines)
    played = motion.effects(lines)
    result: dict = {"scenario": name, "scale": SCALE, "renderer": session.config.renderer, "moments": len(moments)}
    # A log with no steps and no probe lines is a process that never heard the probe: the environment did not reach it.
    result["probe_roots"] = motion.probes(lines)
    result["each"] = [
        motion.summarise((at - 0.05, at + FOLLOW_S), written, presented, stepped, played=played) for at in moments
    ]
    first, last = moments[0], moments[-1]
    result["all"] = motion.summarise((first - 0.05, last + FOLLOW_S), written, presented, stepped, played=played)
    result.update(extra or {})
    (session.artefacts / f"motion-{name}.json").write_text(json.dumps(result, indent=1))
    print(json.dumps({key: value for key, value in result.items() if key != "each"}, indent=1))
    return result


def test_the_calendar_month_switch(top_bar_start):  # noqa: F811
    """Page Down on the open calendar slides to the next month: six switches a second apart, then four 90 ms apart."""
    session = top_bar_start()
    at_scale(session)
    before, _ = open_popup(session, "clock", "popup-calendar")
    card = calendar_box(session)
    session.settled(card, quiet=0.6)
    moments = []
    for _ in range(6):
        moments.append(time.monotonic())
        session.key("Next", settle=1.2)
    burst = []
    for _ in range(4):
        burst.append(time.monotonic())
        session.key("Prior", settle=0.09)
    time.sleep(1.0)
    result = report(session, "calendar-month-switch", moments, {"burst": burst})
    lines = log_lines(session)
    result["burst"] = motion.summarise(
        (burst[0] - 0.05, burst[-1] + FOLLOW_S),
        motion.writes(lines),
        motion.frames(lines),
        motion.steps(lines),
        played=motion.effects(lines),
    )
    (session.artefacts / "motion-calendar-month-switch.json").write_text(json.dumps(result, indent=1))
    session.key("Escape")
    gone(session, before)


def test_the_control_centre_opening(control_centre_start):  # noqa: F811
    session = control_centre_start(motion=True, timing=True)
    at_scale(session)
    session.settled()
    moments = []
    for _ in range(4):
        moments.append(time.monotonic())
        request(session, "open")
        time.sleep(1.4)
        request(session, "close")
        time.sleep(1.2)
    report(session, "control-centre-open", moments)


def test_a_notification_toast(notifications_start):  # noqa: F811
    session = notifications_start(reduced_motion=False)
    at_scale(session)
    session.settled()
    moments = []
    for number in range(4):
        moments.append(time.monotonic())
        notify(session, f"Toast {number}", "report.pdf was saved to Downloads", app="Files", timeout_ms=1500)
        time.sleep(2.6)
    report(session, "notification-toast", moments)


def test_an_application_window_plays_its_motions(pytestconfig, plugin_stack, artifact_root):
    """`crates/ui/examples/motion_probe` (named by `BINGUX_MOTION_PROBE_BIN`) slides a month grid and opens a block every 1.5 s in a
    window of its own, a Wayland client paced by the compositor's frame callbacks, with its frame times printed to its log."""
    probe = os.environ.get("BINGUX_MOTION_PROBE_BIN")
    if not probe:
        pytest.skip(
            "BINGUX_MOTION_PROBE_BIN names the built example (cargo build --release --example motion_probe --features winit)"
        )
    config = SessionConfig(renderer=pytestconfig.getoption("--renderer"))
    with Session(
        plugin_stack,
        artifact_root / "motion-application",
        name="motion-application",
        gpu=pytestconfig.getoption("--gpu"),
        desktop="plugins",
        config=config,
        services=(),
        env={"BINGUX_FRAME_STATS": "1"},
    ) as session:
        at_scale(session)
        session.launch([probe], title="Motion probe")
        began = time.monotonic()
        time.sleep(13.0)
        report(session, "application-window", [began + 1.0 + 1.5 * n for n in range(8)])
