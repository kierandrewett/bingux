"""`Session.frames_around` takes frames from several threads around an action and has none of them running when it returns. A
stand-in for the session answers the captures: nothing is started here."""

import threading
import time

import pytest

from bxdesktop import Session

pytestmark = pytest.mark.fast

SAMPLERS = 4


class Stage:
    """What `frames_around` asks of a session: `capture`, one call after another from each thread."""

    def __init__(self, hold: float = 0.005) -> None:
        self.calls: list[tuple[str, int | None]] = []
        self.lock = threading.Lock()
        self.hold = hold
        # Set by the first capture under each name, so that a test waits for the threads and not for a time.
        self.first = {f"grim-sampler-{number}": threading.Event() for number in range(SAMPLERS)}

    def capture(self, stem: str = "grim-out", level: int | None = None, cursor: bool = False) -> tuple[str, int]:
        with self.lock:
            self.calls.append((stem, level))
            number = len(self.calls)
        if stem in self.first:
            self.first[stem].set()
        time.sleep(self.hold)
        return stem, number


def test_each_thread_takes_frames_under_a_name_of_its_own_and_the_action_runs_while_they_do():
    stage = Stage()
    ran: list[int] = []
    seen_by_action: list[bool] = []

    def action() -> None:
        ran.append(1)
        # The action returns once every thread has taken a frame: they are capturing while it runs.
        seen_by_action.append(all(event.wait(30) for event in stage.first.values()))

    frames = Session.frames_around(stage, action, 0.0, samplers=SAMPLERS)  # type: ignore[arg-type]
    assert ran == [1], "the action runs once"
    assert seen_by_action == [True], "every thread was capturing while the action ran"
    assert {stem for stem, _ in frames} == set(stage.first)
    assert {level for _, level in stage.calls} == {1}, "the frames are written with the quick compression"
    assert len(frames) == len(stage.calls) >= SAMPLERS, "every capture came back in the list"


def test_no_thread_is_capturing_when_it_returns_and_one_that_fails_does_not_hide_the_action():
    # A capture takes 50 ms, so a thread that was not joined is still inside one when the call returns.
    stage = Stage(hold=0.05)
    before = threading.active_count()
    Session.frames_around(stage, lambda: None, 0.0, samplers=3)  # type: ignore[arg-type]
    assert threading.active_count() == before, "the threads were joined"

    def broken() -> None:
        raise RuntimeError("the action failed")

    with pytest.raises(RuntimeError, match="the action failed"):
        Session.frames_around(stage, broken, 0.0, samplers=3)  # type: ignore[arg-type]
    assert threading.active_count() == before, "the threads were joined when the action raised"
