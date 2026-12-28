"""Maximise, minimise and restore of a framed window in a real Gnoblin session (design/surfaces/window-frames.md).

The window's frame (`bingux-window-frames`) pins its bar and handles to the window, so the bar is as wide as the window in every frame of
a motion, and the window shows a new size only once the bar has a picture of it. These tests hold the visible result to the settings of
`window-state`: the motion is a window's own (`maximize-motion`, `maximize-duration`), minimise and restore take part in it, and a seat
that asks for reduced motion gets all of them at once. They run on every renderer (`--renderer software`, `gles`).
"""

# ruff: noqa: F811
# The fixtures `binary` and `start` are those of the window-frames tests; a test names them as arguments.
from __future__ import annotations

import time

import pytest
from test_window_frames import (  # noqa: F401
    binary,
    button_point,
    frame_of,
    open_terminal,
    rect,
    start,
    wait_state,
    window_now,
)

pytestmark = [pytest.mark.needs_gnoblin]

# A motion long enough that a poll sees the window between its two sizes, and short enough for a test.
MOTION = (("maximize-motion", "true"), ("maximize-duration", 1500))


def maximise_with_the_button(session, client) -> None:
    window = window_now(session, client)
    session.click(*button_point(window, frame_of(session, client), 1), settle=0.0)


def minimise_with_the_button(session, client) -> None:
    window = window_now(session, client)
    session.click(*button_point(window, frame_of(session, client), 0), settle=0.0)


def test_with_reduced_motion_a_maximise_is_instant(start):
    session = start(state=MOTION)
    client = open_terminal(session, "instant", at=(300, 250))
    maximise_with_the_button(session, client)
    seen = wait_state(session, client, lambda w: w.get("maximised"), "the window to maximise", timeout=3.0)
    assert seen["width"] >= session.size[2] - 2, (
        f"a seat that asks for reduced motion gets the size at once, {rect(seen)}"
    )


def test_with_reduced_motion_a_minimise_and_a_restore_are_instant(start):
    session = start(state=MOTION)
    client = open_terminal(session, "tuck", at=(300, 250))
    before = rect(window_now(session, client))
    minimise_with_the_button(session, client)
    wait_state(session, client, lambda w: w.get("minimised"), "the window to minimise", timeout=3.0)
    session.gnoblinctl("window", "call", str(client.window["id"]), "unminimise", check=False)
    restored = wait_state(session, client, lambda w: not w.get("minimised"), "the window to be restored", timeout=3.0)
    assert rect(restored) == before, "the window comes back where it was"


def test_with_motion_a_maximise_passes_through_sizes_in_between_and_ends_on_the_area(start):
    session = start(state=MOTION, env={"BINGUX_REDUCED_MOTION": "0"})
    client = open_terminal(session, "glide", at=(300, 250))
    floating = rect(window_now(session, client))
    maximise_with_the_button(session, client)
    widths: set[int] = set()
    deadline = time.monotonic() + 6
    while time.monotonic() < deadline:
        window = window_now(session, client)
        widths.add(int(window["width"]))
        if window.get("maximised") and window["width"] >= session.size[2] - 2 and time.monotonic() > deadline - 4:
            break
        time.sleep(0.05)
    assert any(floating[2] < width < session.size[2] - 2 for width in widths), f"widths seen: {sorted(widths)}"
    assert max(widths) >= session.size[2] - 2, "the window ends on the work area"


def test_with_motion_a_minimised_window_is_minimised_when_the_motion_ends_and_comes_back_where_it_was(start):
    session = start(state=MOTION, env={"BINGUX_REDUCED_MOTION": "0"})
    client = open_terminal(session, "motion", at=(300, 250))
    before = rect(window_now(session, client))
    minimise_with_the_button(session, client)
    time.sleep(0.4)
    assert not window_now(session, client).get("minimised"), "the window is still on its way"
    wait_state(session, client, lambda w: w.get("minimised"), "the window to be minimised", timeout=6.0)
    session.gnoblinctl("window", "call", str(client.window["id"]), "unminimise", check=False)
    restored = wait_state(session, client, lambda w: not w.get("minimised"), "the window to be restored", timeout=6.0)
    time.sleep(1.8)
    assert rect(window_now(session, client)) == before, f"back where it was, {rect(restored)}"
