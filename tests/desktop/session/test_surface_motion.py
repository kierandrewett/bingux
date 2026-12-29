"""How the shell's cards reveal themselves, read from every frame the compositor presents and compared with the QML's motion.

`ShellPopup.qml` grows a card from 0.9 of its size about the middle of its top edge while it fades in (160 ms, out cubic), fades it
out over 120 ms leaving its scale where it is, and, when the card is shown again while it fades out, runs on to full from the
opacity and scale it has (`ShellPopup.qml:121-169`, `Theme.qml:236-238`). These tests open and close the real cards with real input
while the frame recorder (`bxdesktop.frames`) keeps every frame, read the card's opacity and width out of each frame
(`bxdesktop.motion`), and hold them to that curve: one request, a close that interrupts an open, and an open that interrupts a close.

A card is read as it is drawn over the blank desktop: its opacity is the share of its own change that the frame has, and its width
the span of columns the frame changes. The delay between a request and the first frame of its motion is not the curve's (the
compositor starts the motion when the card's first picture reaches it): it is fitted, and has to be between 0 and 0.6 s.

On the software renderer the flat look has no motion (`Theme.reducedMotion`), so the surfaces whose motion the flat look turns off
are skipped there, as the control centre's own motion tests are.
"""

from __future__ import annotations

import json
import time
from dataclasses import dataclass
from typing import Callable

import numpy as np
import pytest
from bxdesktop import Session, motion

# The sessions are the other modules' own, started the way their tests start them.
from test_control_centre import (  # noqa: F401
    bar_library,
    control_centre_library,
    peer_library,
)
from test_control_centre import card_box as cc_box
from test_control_centre import request as cc_request
from test_control_centre import start as control_centre_start  # noqa: F401
from test_top_bar import (  # noqa: F401
    binaries,
    below_bar,
    centre,
    idle,
)
from test_top_bar import start as bar_start  # noqa: F401

pytestmark = pytest.mark.needs_gnoblin

ATTEMPTS = 6
# How many frames in the middle of a motion a reading needs before it says anything about the curve.
PART_WAY = 2
# The root-mean-square gap between the opacities read and the curve's, after the delay is fitted. A frame is a bracket of when it
# was on the screen, not a moment, so this is not zero.
CURVE_ERROR = 0.12
# How much narrower than the card at rest it may be at 0.9 and how much wider than it at 1: the width is read against a threshold.
WIDTH_SLACK = 0.03


@dataclass
class Card:
    """What a test needs of one kind of card, as the session it is in has it.

    `open_card` and `close_card` make the request; `show` and `hide` make it only when the card is not already in that state as far
    as the test knows, because the bar's controls toggle: a second press of an open card's control closes it.
    """

    name: str
    session: Session
    open_card: Callable[[], None]
    close_card: Callable[[], None]
    region: tuple[int, int, int, int]
    # The seconds the card takes to open and to close in the QML, and the scale it opens from.
    opens: float = motion.OPEN_SECONDS
    closes: float = motion.CLOSE_SECONDS
    from_scale: float = motion.FROM_SCALE
    up: bool = False

    def show(self) -> None:
        if not self.up:
            self.up = True
            self.open_card()

    def hide(self) -> None:
        if self.up:
            self.up = False
            self.close_card()

    def settle(self, up: bool) -> None:
        """Puts the card in the state `up` and waits for it to stop moving."""
        (self.show if up else self.hide)()
        time.sleep(0.9)
        self.session.settled()

    def rest(self) -> tuple[np.ndarray, np.ndarray]:
        """The screen without the card and with it, both settled; the card is left closed."""
        self.settle(False)
        blank = self.session.settled().pixels.copy()
        self.settle(True)
        final = self.session.settled().pixels.copy()
        self.settle(False)
        return blank, final


def play(card: Card, steps: list[tuple[float, str]], tail: float = 0.9):
    """Runs `steps` (a pause in seconds, then `show` or `hide`) while every frame is recorded.

    Returns the frames, the requests (each at the moment its call returned) and the moment each call began.
    """
    recorder = card.session.frame_recorder()
    recorder.limit = 400
    recorder.start()
    requests: list[motion.Request] = []
    began: list[float] = []
    try:
        time.sleep(0.3)
        for pause, what in steps:
            time.sleep(pause)
            began.append(time.monotonic())
            (card.show if what == "show" else card.hide)()
            requests.append(motion.Request(time.monotonic(), 1.0 if what == "show" else 0.0))
        time.sleep(tail)
    finally:
        frames = recorder.stop()
    return frames, requests, began


@dataclass
class Fit:
    error: float
    delays: list[float]
    inside: list
    simulated: list[tuple[float, float]]


def fitted(card: Card, readings, requests, began) -> Fit:
    """The curve fitted to the opacities read, over the frames from the first request on, with the delay of each request chosen
    in turn (a call takes a while to return, and the compositor starts each motion when its own picture arrives)."""
    window = (began[0] - 0.05, requests[-1].at + 1.0)
    inside = [r for r in readings if window[0] <= r.at <= window[1]]
    times = [r.at for r in inside]

    def error(delays: list[float]) -> float:
        simulated = _simulate_each(requests, delays, times, card)
        return float(np.sqrt(np.mean([(r.opacity - s[0]) ** 2 for r, s in zip(inside, simulated, strict=True)])))

    delays = [0.1] * len(requests)
    best = error(delays) if inside else 1.0
    for _ in range(3):
        for index in range(len(requests)):
            for delay in np.arange(-0.15, 0.5, 0.01):
                trial = delays[:]
                trial[index] = float(delay)
                value = error(trial) if inside else 1.0
                if value < best:
                    best, delays = value, trial
    return Fit(best, delays, inside, _simulate_each(requests, delays, times, card))


def _simulate_each(requests, delays, times, card: Card):
    """`motion.simulate` with a delay of its own for each request: each request is moved by its delay and played at none."""
    shifted = [motion.Request(r.at + d, r.to) for r, d in zip(requests, delays, strict=True)]
    return motion.simulate(
        shifted, 0.0, times, open_seconds=card.opens, close_seconds=card.closes, from_scale=card.from_scale
    )


def report(card: Card, label: str, fit: Fit) -> None:
    rows = [
        {"at": round(r.at, 3), "opacity": round(r.opacity, 3), "width": r.width, "top": r.top, "curve": round(c[0], 3)}
        for r, c in zip(fit.inside, fit.simulated, strict=True)
    ]
    path = card.session.artefacts / f"surface-motion-{card.name}-{label}.json"
    path.write_text(json.dumps({"delays": fit.delays, "error": fit.error, "frames": rows}, indent=1))
    print(f"{card.name} {label}: delays {fit.delays} rms {fit.error:.3f} over {len(rows)} frames")


def a_run(card: Card, label: str, steps, rest, start_up: bool, needs_part_way: int = PART_WAY):
    """Plays `steps` up to `ATTEMPTS` times, from the card open or closed as `start_up` says, until the recording has frames part
    way; returns the readings, the requests, when each began, and the fit of the last attempt."""
    blank, final = rest
    for _ in range(ATTEMPTS):
        card.settle(start_up)
        frames, requests, began = play(card, steps)
        readings = motion.read(frames, blank, final, card.region)
        fit = fitted(card, readings, requests, began)
        if len(motion.in_motion(fit.inside)) >= needs_part_way:
            break
    report(card, label, fit)
    return readings, requests, began, fit


def width_ratio_ok(card: Card, readings, rest_width: float, window) -> None:
    """The card is never wider than it ends, nor narrower than the scale it opens from allows, in the frames it shows well in."""
    for reading in readings:
        if not window[0] <= reading.at <= window[1] or reading.width is None or reading.opacity < 0.35:
            continue
        ratio = reading.width / rest_width
        assert card.from_scale - WIDTH_SLACK <= ratio <= 1.0 + WIDTH_SLACK, (
            f"{card.name}: the card is {ratio:.3f} of its width at {reading.at:.3f} s (opacity {reading.opacity:.2f})"
        )


# ---- the cards --------------------------------------------------------------------------------------------------------------


@pytest.fixture
def control_centre(request, control_centre_start):  # noqa: F811
    if request.config.getoption("--renderer") == "software":
        pytest.skip("the flat look has no motion; the glass look is tested on --renderer gles")
    session = control_centre_start(motion=True)
    left, top, right, bottom = cc_box(session)
    return Card(
        "control-centre",
        session,
        lambda: cc_request(session, "open"),
        lambda: cc_request(session, "close"),
        (left - 30, top - 10, right + 30, bottom),
    )


def bar_card(bar_start, control: str) -> Card:  # noqa: F811
    session = bar_start()
    idle(session)
    return Card(
        f"bar-{control}",
        session,
        lambda: session.click(*centre(session, control)),
        lambda: session.click(*centre(session, control)),
        below_bar(session),
    )


@pytest.fixture
def bar_clock(bar_start):  # noqa: F811
    return bar_card(bar_start, "clock")


@pytest.fixture
def bar_metrics(bar_start):  # noqa: F811
    return bar_card(bar_start, "metrics")


CARDS = ["control_centre", "bar_clock", "bar_metrics"]


@pytest.fixture
def card(request):
    return request.getfixturevalue(request.param)


def cards():
    return pytest.mark.parametrize("card", CARDS, indirect=True)


# ---- one request ------------------------------------------------------------------------------------------------------------


@cards()
def test_a_card_opens_by_fading_and_growing_along_the_popup_curve(card: Card):
    rest = card.rest()
    blank, final = rest
    rest_width = motion.width_of(final, blank, card.region)
    readings, requests, began, fit = a_run(card, "open", [(0.2, "show")], rest, start_up=False)
    part = len(motion.in_motion(fit.inside))
    assert part >= PART_WAY, (
        f"{card.name}: the recording shows the card part way in {part} frames of {len(fit.inside)} in {ATTEMPTS} openings"
    )
    assert fit.error <= CURVE_ERROR, (
        f"{card.name}: the opacities follow {card.opens * 1000:.0f} ms of out cubic to within {fit.error:.3f} (delay "
        f"{fit.delays}): {[(round(r.at - began[0], 3), round(r.opacity, 2)) for r in fit.inside]}"
    )
    assert 0.0 <= fit.delays[0] <= 0.6, f"the motion starts {fit.delays[0]:.3f} s after the request"
    width_ratio_ok(card, readings, rest_width, (began[0], requests[-1].at + 1.0))
    last = [r for r in fit.inside if r.at > requests[0].at + 0.8]
    assert last and all(abs(r.opacity - 1.0) < 0.05 for r in last), "the card ends whole"
    # It grows about its top edge: no frame that shows it has its top anywhere but where it ends.
    tops = {r.top for r in fit.inside if r.opacity > 0.5 and r.top is not None}
    assert max(tops) - min(tops) <= 3, f"{card.name}: the top edge moves: {sorted(tops)}"


@cards()
def test_a_card_closes_by_fading_and_keeps_its_scale(card: Card):
    rest = card.rest()
    blank, final = rest
    rest_width = motion.width_of(final, blank, card.region)
    readings, requests, began, fit = a_run(card, "close", [(0.2, "hide")], rest, start_up=True)
    assert fit.error <= CURVE_ERROR, (
        f"{card.name}: the opacities follow {card.closes * 1000:.0f} ms of out cubic to within {fit.error:.3f} (delay {fit.delays})"
    )
    for reading in fit.inside:
        if reading.width is not None and reading.opacity > 0.35:
            assert reading.width / rest_width >= 1.0 - WIDTH_SLACK, (
                f"{card.name}: the card shrinks while it fades: {reading.width / rest_width:.3f} at {reading.opacity:.2f}"
            )


# ---- a request in the middle of another -------------------------------------------------------------------------------------


@cards()
def test_a_close_in_the_middle_of_an_open_fades_out_from_where_the_card_is(card: Card):
    """Open, then close 60 ms later: the opacity goes down from the value it has reached, not from 1 and not from 0."""
    rest = card.rest()
    readings, requests, began, fit = a_run(
        card, "open-then-close", [(0.2, "show"), (0.06, "hide")], rest, start_up=False
    )
    assert fit.error <= CURVE_ERROR + 0.04, (
        f"{card.name}: one fade up and one fade down from where it was, to within {fit.error:.3f} (delays {fit.delays}): "
        f"{[(round(r.at - began[0], 3), round(r.opacity, 2)) for r in fit.inside]}"
    )
    peak = max(r.opacity for r in fit.inside)
    after = [r for r in fit.inside if r.at >= requests[1].at + max(fit.delays[1], 0.0) + 0.05]
    assert after, "the recording reaches past the close"
    assert all(r.opacity <= peak + 0.06 for r in after), f"{card.name}: the card rises again after the close"
    assert min(r.opacity for r in after) < 0.15, f"{card.name}: the card goes out"


@cards()
def test_an_open_in_the_middle_of_a_close_runs_on_from_the_opacity_the_card_has(card: Card):
    """Shown again 50 ms into the fade out: no second card, and the opacity goes up from where it stood, never from nothing."""
    rest = card.rest()
    blank, final = rest
    rest_width = motion.width_of(final, blank, card.region)
    readings, requests, began, fit = a_run(
        card, "close-then-open", [(0.2, "hide"), (0.05, "show")], rest, start_up=True
    )
    assert fit.error <= CURVE_ERROR + 0.04, (
        f"{card.name}: a fade out and then a fade in from where it was, to within {fit.error:.3f} (delays {fit.delays}): "
        f"{[(round(r.at - began[0], 3), round(r.opacity, 2)) for r in fit.inside]}"
    )
    reopened = requests[1].at + fit.delays[1]
    low = min((r.opacity for r in fit.inside if r.at >= began[1] - 0.02), default=1.0)
    start = max((r.opacity for r in fit.inside if r.at <= began[1]), default=1.0)
    assert low >= 0.35 * start or low > 0.2, (
        f"{card.name}: the card went to {low:.2f} from {start:.2f}: it started again from nothing"
    )
    last = [r for r in fit.inside if r.at > reopened + 0.8]
    assert last and all(abs(r.opacity - 1.0) < 0.05 for r in last), "the card ends whole"
    # One card: no frame is wider than the card at rest.
    for reading in fit.inside:
        if reading.width is not None:
            assert reading.width <= rest_width * (1.0 + WIDTH_SLACK) + 4, (
                f"{card.name}: a second card beside the first: {reading.width} wide at {reading.at:.3f}"
            )
    card.session.log_report().assert_clean()
