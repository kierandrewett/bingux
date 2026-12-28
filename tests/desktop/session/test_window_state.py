"""Maximise, minimise and restore of a framed window in a real Gnoblin session (design/surfaces/window-frames.md).

The window's frame (`bingux-window-frames`) pins its bar and handles to the window, so the bar is as wide as the window in every frame of
a motion, and the window shows a new size only once the bar has a picture of it. These tests hold the visible result to the settings of
`window-state`: the motion is a window's own (`maximize-motion`, `maximize-duration`), minimise takes part in it, and a seat that asks
for reduced motion (`reduced-motion` in the `appearance` block) gets all of it at once. They run on every renderer
(`--renderer software`, `gles`).

A motion is read from what the plugin recorded of it (`window-frames::history`: every state the window went through, each with the
time the plugin saw it) after it has ended, and each wait is for a state to be there. A poll of the window sees the states it lands on,
which a busy machine decides: a test that reads a 1.5 s motion by polling sees it all, or nothing of it, depending on the load.
Where a test holds the time a state came at against a time of its own, it is the direction a slow machine cannot break: a window
that waits for a motion to end is minimised no sooner than the motion lasts, however late the machine runs the turn that notes it.
"""

# ruff: noqa: F811
# The fixtures `binary` and `start` are those of the window-frames tests; a test names them as arguments.
from __future__ import annotations

import time

import pytest
from bxdesktop.kdl import Block
from test_window_frames import (  # noqa: F401
    binary,
    button_point,
    frame_of,
    history_of,
    open_terminal,
    rect,
    start,
    wait_state,
    window_now,
)

pytestmark = [pytest.mark.needs_gnoblin]

# The compositor's setting for a seat that asks for reduced motion: window changes land at once.
REDUCED = Block("appearance", (("reduced-motion", True),))
# Longest a motion may last (`maximize-duration` takes 1 to 10000): a minimise that waits for it is plainly late, and one that does not
# wait is plainly early, however slow the machine is.
LONGEST = 10_000
# How long the motions of the tests that play one last: long enough for a slow machine to take several frames of it.
MOTION = 4_000
# How early a motion's end may be seen, for the clock the compositor starts a motion on: one slow frame.
SLACK = 1_000
# The window buttons, in the order of the bar.
MINIMISE, MAXIMISE = 0, 1


def settings(duration: int) -> tuple[tuple[str, object], ...]:
    return (("maximize-motion", True), ("maximize-duration", duration))


def now_ms() -> int:
    return int(time.time() * 1000)


def press_button(session, client, at: int) -> int:
    """Presses window button `at` and says when, in milliseconds since the Unix epoch: a little before the press, so that no
    motion it starts began earlier."""
    window = window_now(session, client)
    point = button_point(window, frame_of(session, client), at)
    pressed = now_ms()
    session.click(*point, settle=0.0)
    return pressed


def restore_with_the_key(session) -> None:
    """The way back of a window with no taskbar: `Super+Shift+H` brings the last minimised window back."""
    session.key("Super_L", "Shift_L", "h", settle=0.3)


def wait_history(session, client, check, what: str, timeout: float = 60.0) -> dict:
    """The first state of the window's history that `check` holds of. A wait that runs out says what the history was."""
    try:
        return session.wait_until(
            lambda: next((state for state in history_of(session, client) if check(state)), None), timeout, what
        )
    except TimeoutError as error:
        raise TimeoutError(f"{error}; the window's history: {history_of(session, client)}") from None


def widths_from(history: list[dict], before: int) -> list[int]:
    """The widths a window had in the states noted after the first `before` of them, and the last one of those, which it started from."""
    return [int(state["width"]) for state in history[max(before - 1, 0) :]]


def whole(session, client) -> bool:
    """Whether the window is drawn at its own opacity: a restore that is still playing has not got there."""
    opacity = ((frame_of(session, client) or {}).get("content") or {}).get("opacity")
    return opacity is None or opacity >= 0.99


def test_with_reduced_motion_a_maximise_is_one_step(start):
    session = start(state=settings(MOTION), blocks=(REDUCED,))
    client = open_terminal(session, "instant", at=(300, 250))
    area = session.size[2]
    floating = rect(window_now(session, client))
    before = len(history_of(session, client))
    press_button(session, client, MAXIMISE)
    wait_history(
        session,
        client,
        lambda state: state["maximised"] and state["width"] >= area - 2,
        "the window to maximise",
    )
    widths = widths_from(history_of(session, client), before)
    assert [width for width in widths if floating[2] < width < area - 2] == [], (
        f"a seat that asks for reduced motion gets the size at once, widths seen: {widths}"
    )


def test_with_reduced_motion_a_minimise_does_not_wait_for_the_motion_and_a_restore_brings_the_window_back(start):
    session = start(state=settings(LONGEST), blocks=(REDUCED,))
    client = open_terminal(session, "tuck", at=(300, 250))
    before = rect(window_now(session, client))
    pressed = press_button(session, client, MINIMISE)
    minimised = wait_history(
        session, client, lambda state: state["minimised"] and state["at"] >= pressed, "the window to minimise"
    )
    waited = minimised["at"] - pressed
    assert waited < LONGEST - SLACK, f"a seat that asks for reduced motion minimises at once, not after {waited} ms"
    restore_with_the_key(session)
    restored = wait_state(session, client, lambda w: not w.get("minimised"), "the window to be restored", timeout=60.0)
    assert rect(restored) == before, "the window comes back where it was"
    session.wait_until(lambda: whole(session, client), 60, "the restored window to be at its own opacity")


def test_with_motion_a_maximise_passes_through_sizes_in_between_and_ends_on_the_area(start):
    session = start(state=settings(MOTION), env={"BINGUX_REDUCED_MOTION": "0"})
    client = open_terminal(session, "glide", at=(300, 250))
    area = session.size[2]
    floating = rect(window_now(session, client))
    before = len(history_of(session, client))
    press_button(session, client, MAXIMISE)
    wait_history(
        session,
        client,
        lambda state: state["maximised"] and state["width"] >= area - 2,
        "the window to end on the work area",
    )
    widths = widths_from(history_of(session, client), before)
    assert [width for width in widths if floating[2] < width < area - 2], f"widths seen: {widths}"
    assert widths == sorted(widths), f"the window grows and does not step back, widths seen: {widths}"
    assert widths[-1] >= area - 2, "the window ends on the work area"


def test_with_motion_a_window_is_minimised_when_the_motion_ends_and_comes_back_where_it_was(start):
    session = start(state=settings(MOTION), env={"BINGUX_REDUCED_MOTION": "0"})
    client = open_terminal(session, "motion", at=(300, 250))
    before = rect(window_now(session, client))
    pressed = press_button(session, client, MINIMISE)
    minimised = wait_history(
        session, client, lambda state: state["minimised"] and state["at"] >= pressed, "the window to minimise"
    )
    waited = minimised["at"] - pressed
    assert waited >= MOTION - SLACK, f"the window is minimised when the motion ends, not after {waited} ms of {MOTION}"
    restore_with_the_key(session)
    restored = wait_state(session, client, lambda w: not w.get("minimised"), "the window to be restored", timeout=60.0)
    assert rect(restored) == before, "the window comes back where it was"
    session.wait_until(lambda: whole(session, client), 60, "the restored window to be at its own opacity")
