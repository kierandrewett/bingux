"""`Session.frames_around` takes frames from several threads around an action and has none of them running when it returns. A
stand-in for the session answers the captures: nothing is started here."""

import threading
import time

import pytest

from bxdesktop import Session

pytestmark = pytest.mark.fast


class Stage:
    """What `frames_around` asks of a session: `capture`, one call after another from each thread."""

    def __init__(self) -> None:
        self.calls: list[tuple[str, int | None]] = []
        self.lock = threading.Lock()

    def capture(self, stem: str = "grim-out", level: int | None = None, cursor: bool = False) -> tuple[str, int]:
        with self.lock:
            self.calls.append((stem, level))
            number = len(self.calls)
        time.sleep(0.005)
        return stem, number


def test_each_thread_takes_frames_under_a_name_of_its_own_and_the_action_runs_while_they_do():
    stage = Stage()
    ran: list[int] = []

    def action() -> None:
        ran.append(1)
        time.sleep(0.05)

    frames = Session.frames_around(stage, action, 0.05, samplers=4)  # type: ignore[arg-type]
    assert ran == [1], "the action runs once"
    assert {stem for stem, _ in frames} == {f"grim-sampler-{number}" for number in range(4)}
    assert {level for _, level in stage.calls} == {1}, "the frames are written with the quick compression"
    assert len(frames) == len(stage.calls) >= 4, (
        "every capture came back in the list, and each thread made one at least"
    )


def test_no_thread_is_capturing_when_it_returns_and_one_that_fails_does_not_hide_the_action():
    stage = Stage()
    Session.frames_around(stage, lambda: None, 0.02, samplers=3)  # type: ignore[arg-type]
    seen = len(stage.calls)
    time.sleep(0.05)
    assert len(stage.calls) == seen, "the threads were joined"

    def broken() -> None:
        raise RuntimeError("the action failed")

    with pytest.raises(RuntimeError, match="the action failed"):
        Session.frames_around(stage, broken, 0.02, samplers=3)  # type: ignore[arg-type]
    seen = len(stage.calls)
    time.sleep(0.05)
    assert len(stage.calls) == seen, "the threads were joined when the action raised"
