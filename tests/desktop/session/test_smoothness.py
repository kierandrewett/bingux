"""A card's motion as the compositor presents it, on the renderer and scale the run names.

A card is right in a frame only when the picture on its node was drawn for the node's size. These tests record every frame the
compositor presents while real input makes cards change (typing into the search field, opening and closing the Control Centre, resting
the pointer on a dock tile), read the card's rectangle and the stamp of the picture inside it out of each frame
(`bxdesktop.smoothness`), and read what the plugin wrote in which turn from its log. The numbers of each scenario go to
`smoothness-<scenario>.json` in the session's artefacts and to the terminal.

Run with `BINGUX_SHELL_PROBE=1 BINGUX_SHELL_TIMING=1` (the stamp and the `shell-write` lines are off otherwise, and the tests skip),
`--renderer software|gles`, and `BINGUX_SMOOTHNESS_SCALE` for the output's scale (2 by default).
"""

from __future__ import annotations

import json
import os
import time

import pytest
from bxdesktop import Session, smoothness

# The sessions are the other modules' own, started the way their tests start them.
from test_control_centre import (  # noqa: F401
    bar_library,
    control_centre_library,
    peer_library,
    request,
)
from test_control_centre import start as control_centre_start  # noqa: F401
from test_dock import APPS, Geometry, dock_binary, wait_dock  # noqa: F401
from test_dock import start as dock_start  # noqa: F401
from test_search import library  # noqa: F401
from test_search import start as search_start  # noqa: F401

pytestmark = pytest.mark.needs_gnoblin

SCALE = float(os.environ.get("BINGUX_SMOOTHNESS_SCALE", "2"))
LIMIT = 200
# How long after a card starts a motion of its own (a fade of 160 ms, a tooltip's dwell before it) its frames are left unjudged.
MOTION_S = 1.0


@pytest.fixture(autouse=True)
def probed():
    if os.environ.get("BINGUX_SHELL_PROBE") != "1" or os.environ.get("BINGUX_SHELL_TIMING") != "1":
        pytest.skip(
            "BINGUX_SHELL_PROBE=1 and BINGUX_SHELL_TIMING=1 make the host stamp its pictures and log its writes"
        )


def at_scale(session: Session) -> None:
    output = session._objects("output")[0]["id"]
    session.gnoblinctl("output", "call", str(output), "apply", f"scale={SCALE}")
    time.sleep(1.0)
    session.relayout()


def log_lines(session: Session) -> list[str]:
    return session.gnoblinctl("log", "--limit", "1000000", check=False, timeout=120).splitlines()


class Recording:
    """The frames the compositor presents between `with` and its end, and the window of the log they belong to."""

    def __init__(self, session: Session) -> None:
        self.session = session
        self.recorder = session.frame_recorder()
        self.recorder.limit = LIMIT
        self.frames: list = []
        self.began = self.ended = 0.0
        self.moments: list[float] = []

    def __enter__(self) -> Recording:
        self.recorder.start()
        self.began = time.monotonic()
        return self

    def __exit__(self, *_) -> None:
        self.ended = time.monotonic()
        self.frames = list(self.recorder.stop())

    def note(self) -> None:
        """A moment at which a card starts a motion of its own (opening, closing, fading in)."""
        self.moments.append(time.monotonic())


def scenario(session: Session, name: str, recording: Recording, blank, popup: str, region=None) -> dict:
    """Reads a recording: the numbers of the card that opened as `popup`, written to the artefacts."""
    lines = log_lines(session)
    opened = smoothness.popups(lines)
    nodes = [node for node, (called, _) in opened.items() if called == popup]
    assert nodes, f"the host logged no popup named {popup}: {opened}"
    node = nodes[-1]
    written = smoothness.writes(lines)
    readings = smoothness.read(recording.frames, blank.pixels, region)
    window = (recording.began - 1.0, recording.ended + 0.2)
    result = smoothness.summary(readings, written, node, opened[node][1], window)

    # A card fades and scales in its own motion, which blurs the stamp, or leaves only the stamp showing at the start of a fade: those
    # frames are not judged. A moment is noted just before the request that starts the motion, so a frame that began a little earlier
    # is the motion's.
    def moving(reading) -> bool:
        mid = (reading.begin + reading.end) / 2
        return any(at - 0.25 <= mid <= at + MOTION_S for at in recording.moments)

    at_rest = [r for r in readings if not moving(r)]
    result["frames_in_motion"] = len(readings) - len(at_rest)
    result["frames_disagreeing_in_motion"] = result["frames_disagreeing"] - len(
        [r for r in at_rest if r.agrees() is False]
    )
    result["frames_disagreeing"] = len([r for r in at_rest if r.agrees() is False])
    result["frames_unreadable_at_rest"] = len([r for r in at_rest if r.unreadable])
    result["scenario"] = name
    result["scale"] = SCALE
    result["slow_turns"] = len([line for line in lines if "shell: slow turn" in line or "shell: slow callback" in line])
    result["readings"] = [
        {
            "at": round((r.begin + r.end) / 2 - recording.began, 3),
            "box": r.box,
            "mark": r.mark and [r.mark.width, r.mark.height],
            "margins": r.margins(),
            "error": r.error(),
            "moving": moving(r),
        }
        for r in readings
    ]
    result["moments"] = [round(at - recording.began, 3) for at in recording.moments]
    (session.artefacts / f"smoothness-{name}.json").write_text(json.dumps(result, indent=1))
    print(json.dumps({key: value for key, value in result.items() if key != "readings"}, indent=1))
    return result


def settled_card(result: dict) -> None:
    """What every card must show in every frame: the picture drawn for its size, and nothing stretched."""
    assert result["frames_with_card"], "the recording shows the card"
    assert result["frames_unreadable_at_rest"] == 0, (
        f"stamps stretched past reading in {result['frames_unreadable_at_rest']} frames"
    )
    assert result["frames_disagreeing"] == 0, (
        f"{result['frames_disagreeing']} frames show a picture drawn for another size"
    )
    assert result["turns_out_of_step"] == 0, (
        f"{result['turns_out_of_step']} turns left the node's size and picture apart"
    )


def test_typing_into_search_resizes_the_card_with_its_picture(search_start):  # noqa: F811
    """The card grows to four rows when the second letter is typed and shrinks back as the letters are deleted, three times."""
    session, daemon = search_start()
    at_scale(session)
    blank = session.settled()
    session.key("Super_L")
    session.wait_until(lambda: smoothness.extent(blank.pixels, session.capture().pixels) is not None, 10, "the card")
    time.sleep(1.0)
    with Recording(session) as recording:
        for _ in range(3):
            session.type("f", settle=0.4)
            session.type("i", settle=1.0)
            session.key("BackSpace", settle=0.4)
            session.key("BackSpace", settle=0.8)
    result = scenario(session, "search-typing", recording, blank, "bingux-search")
    assert result["height_step_px"]["count"], "the card changed height in the recording"
    settled_card(result)


def test_opening_and_closing_the_control_centre_keeps_its_picture_with_its_size(control_centre_start):  # noqa: F811
    session = control_centre_start(motion=True, timing=True)
    at_scale(session)
    blank = session.settled()
    with Recording(session) as recording:
        for _ in range(2):
            recording.note()
            request(session, "open")
            time.sleep(1.2)
            recording.note()
            request(session, "close")
            time.sleep(1.0)
    result = scenario(session, "control-centre-open-close", recording, blank, "bingux-controls")
    assert result["frames_with_card"], "the recording shows the card"
    assert result["turns_out_of_step"] == 0, (
        f"{result['turns_out_of_step']} turns left the node's size and picture apart"
    )
    assert result["frames_unreadable_at_rest"] == 0
    assert result["frames_disagreeing"] == 0


def wait_dock_at_scale(session: Session, geometry: Geometry):
    """`wait_dock` for an output that is not at scale 1: the geometry is in logical pixels, the captures are in the output's."""
    x, y = geometry.tile_x(0), geometry.y

    def drawn() -> bool:
        box = tuple(round(value * SCALE) for value in (x - 20, y - 20, x + 20, y + 20))
        return not session.capture().is_blank(box, spread=6)

    session.wait_until(drawn, 40.0, "the dock to be drawn")
    return session.settled(tuple(round(value * SCALE) for value in geometry.region))


def test_resting_on_a_dock_tile_keeps_the_tooltip_with_its_picture(dock_start):  # noqa: F811
    session = dock_start()
    at_scale(session)
    geometry = Geometry(session, 2)
    blank = wait_dock_at_scale(session, geometry)
    x = geometry.tile_x(0)
    # Where the tooltip's card shows, in the frames' own pixels: over the tile, above the dock.
    above = tuple(round(value * SCALE) for value in (x - 200, geometry.top - 90, x + 200, geometry.top - 2))
    with Recording(session) as recording:
        for _ in range(3):
            recording.note()
            session.move(x, int(geometry.centre_y), settle=1.2)
            recording.note()
            session.move(x, int(geometry.top) - 200, settle=0.8)
    result = scenario(session, "dock-hover", recording, blank, "bingux-dock-tooltip", region=above)
    assert result["turns_out_of_step"] == 0, (
        f"{result['turns_out_of_step']} turns left the node's size and picture apart"
    )
    assert result["frames_unreadable_at_rest"] == 0
    assert result["frames_disagreeing"] == 0
