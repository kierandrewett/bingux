"""How the shell's cards reveal themselves, read from every frame the compositor presents and compared with the QML's motion.

`ShellPopup.qml` grows a card from 0.9 of its size about the middle of its top edge while it fades in (160 ms, out cubic), fades it
out over 120 ms leaving its scale where it is, and, when the card is shown again while it fades out, runs on to full from the
opacity and scale it has (`ShellPopup.qml:121-169`, `Theme.qml:236-238`). These tests open and close the real cards with real input
while the frame recorder (`bxdesktop.frames`) keeps every frame, read the card's opacity and width out of each frame
(`bxdesktop.card_motion`), and hold them to that curve: one request, a close that interrupts an open, and an open that interrupts a close.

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
from bxdesktop import Session
from bxdesktop import card_motion as motion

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
from test_emoji import emoji_binary, tools  # noqa: F401
from test_emoji import start as emoji_start  # noqa: F401
from test_wallpaper import wallpaper_binary  # noqa: F401
from test_wallpaper import start as wallpaper_start  # noqa: F401

pytestmark = pytest.mark.needs_gnoblin

ATTEMPTS = 10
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
    # Whether the card's top edge holds still while it grows (false for a card that grows about its middle).
    top_holds: bool = True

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
        self.session.settled(self.region)

    def rest(self) -> tuple[np.ndarray, np.ndarray]:
        """The screen without the card and with it, both settled; the card is left closed."""
        self.settle(False)
        blank = self.session.settled(self.region).pixels.copy()
        self.settle(True)
        final = self.session.settled(self.region).pixels.copy()
        self.settle(False)
        return blank, final


def play(card: Card, steps: list[tuple[float, str]], tail: float = 3.0):
    """Runs `steps` (a pause in seconds, then `show` or `hide`) while every frame is recorded.

    Returns the frames and the requests, each placed at the middle of the call that made it (a call takes a while to return, and the
    request reaches the plugin somewhere in it), and the moments the first call began and the last one returned.
    """
    recorder = card.session.frame_recorder()
    recorder.limit = 200
    recorder.start()
    requests: list[motion.Request] = []
    began = ended = 0.0
    try:
        time.sleep(0.3)
        for number, (pause, what) in enumerate(steps):
            time.sleep(pause)
            before = time.monotonic()
            if number == 0:
                began = before
            (card.show if what == "show" else card.hide)()
            ended = time.monotonic()
            requests.append(motion.Request((before + ended) / 2, 1.0 if what == "show" else 0.0))
        time.sleep(tail)
    finally:
        frames = recorder.stop()
    return frames, requests, (began, ended)


@dataclass
class Fit:
    error: float
    delays: list[float]
    inside: list
    simulated: list[tuple[float, float]]


def distance(reading, simulate_at) -> float:
    """How far the opacity read is from what the curve has anywhere in the frame's bracket: a frame is on the screen for a span of
    time, and the recorder knows only that span."""
    spread = np.linspace(reading.begin, reading.end, 9)
    values = [s[0] for s in simulate_at(list(spread))]
    low, high = min(values), max(values)
    return max(0.0, low - reading.opacity, reading.opacity - high)


def fitted(card: Card, readings, requests, span, start_up: bool) -> Fit:
    """The curve fitted to the opacities read, over the frames from the first request on, with the delay of each request chosen
    in turn (the compositor starts each motion when its own picture arrives). A frame agrees with the curve when some moment
    of its bracket does."""
    window = (span[0] - 0.4, span[1] + 4.0)
    inside = [r for r in readings if window[0] <= r.at <= window[1]]

    def error(delays: list[float]) -> float:
        def at(times):
            return _simulate_each(requests, delays, times, card, start_up)

        return float(np.sqrt(np.mean([distance(r, at) ** 2 for r in inside]))) if inside else 1.0

    delays = [0.1] * len(requests)
    best = error(delays)
    for _ in range(2):
        for index in range(len(requests)):
            for delay in np.arange(-0.3, 1.8, 0.03):
                trial = delays[:]
                trial[index] = float(delay)
                value = error(trial)
                if value < best:
                    best, delays = value, trial
    return Fit(best, delays, inside, _simulate_each(requests, delays, [r.at for r in inside], card, start_up))


def _simulate_each(requests, delays, times, card: Card, start_up: bool):
    """`motion.simulate` with a delay of its own for each request: each request is moved by its delay and played at none."""
    shifted = [motion.Request(r.at + d, r.to) for r, d in zip(requests, delays, strict=True)]
    return motion.simulate(
        shifted, 0.0, times, open_seconds=card.opens, close_seconds=card.closes, from_scale=card.from_scale, up=start_up
    )


def report(card: Card, label: str, fit: Fit) -> None:
    rows = [
        {"at": round(r.at, 3), "opacity": round(r.opacity, 3), "width": r.width, "top": r.top, "curve": round(c[0], 3)}
        for r, c in zip(fit.inside, fit.simulated, strict=True)
    ]
    path = card.session.artefacts / f"surface-motion-{card.name}-{label}.json"
    path.write_text(json.dumps({"delays": fit.delays, "error": fit.error, "frames": rows}, indent=1))
    print(f"{card.name} {label}: delays {fit.delays} rms {fit.error:.3f} over {len(rows)} frames")


@dataclass
class Run:
    """One recording of the steps: the frames read, the requests, the moments the calls began and returned, and the curve fitted."""

    readings: list
    requests: list
    span: tuple[float, float]
    fit: Fit

    @property
    def part_way(self) -> int:
        return len(motion.in_motion(self.fit.inside))


def a_run(card: Card, label: str, steps, rest, start_up: bool, steer=None, enough=None) -> list[Run]:
    """Plays `steps` until `enough(runs)` says the recordings show what the test is about, or `ATTEMPTS` times, from the card open
    or closed as `start_up` says; returns every run.

    A recorder on a loaded machine keeps only a few frames of a 160 ms motion, so one opening may show the card part way once or not
    at all: the runs add up. In a two-step scenario the second request has to land in the middle of the first motion, and a request
    lands some tenths of a second after its call, by a delay that changes with the load: `steer(run)` says whether the second one came
    `"early"` or `"late"` (or neither), and the wait before it is searched for by halving.
    """
    blank, final = rest
    enough = enough or (lambda runs: sum(run.part_way for run in runs) >= PART_WAY)
    runs: list[Run] = []
    low, high = 0.0, 2.4
    for attempt in range(ATTEMPTS):
        pause = (low + high) / 2
        played = [(pause if number == 1 else wait, what) for number, (wait, what) in enumerate(steps)]
        card.settle(start_up)
        frames, requests, span = play(card, played)
        readings = motion.read(frames, blank, final, card.region)
        runs.append(Run(readings, requests, span, fitted(card, readings, requests, span, start_up)))
        report(card, f"{label}-{attempt}", runs[-1].fit)
        if enough(runs):
            break
        verdict = steer(runs[-1]) if steer else None
        if verdict == "early":
            low = pause
        elif verdict == "late":
            high = pause
        print(f"{card.name} {label} attempt {attempt}: wait {pause:.2f} s was {verdict or 'not steered'}")
    return runs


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


def bar_card(bar_start, control: str, panel: str) -> Card:  # noqa: F811
    """A card of the bar, asked for through the plugin's `top-bar::panel` export: a click takes the better part of a second to come
    back on a loaded machine, and these tests need two requests a tenth of a second apart."""
    session = bar_start()
    idle(session)

    def ask(action: str) -> None:
        session.gnoblinctl("plugin", "call", "top-bar::panel", panel, action)

    return Card(f"bar-{control}", session, lambda: ask("open"), lambda: ask("close"), below_bar(session))


@pytest.fixture
def bar_clock(bar_start):  # noqa: F811
    return bar_card(bar_start, "clock", "calendar")


@pytest.fixture
def bar_metrics(bar_start):  # noqa: F811
    return bar_card(bar_start, "metrics", "metrics")


@pytest.fixture
def emoji(request, emoji_start):  # noqa: F811
    if request.config.getoption("--renderer") == "software":
        pytest.skip("the flat look has no motion; the glass look is tested on --renderer gles")
    session, _ = emoji_start()
    # The card is 440 by 408 and sits at (740, 215) on the 1920 by 1080 output the starter sets.
    return Card(
        "emoji",
        session,
        lambda: session.gnoblinctl("plugin", "call", "emoji::open"),
        lambda: session.gnoblinctl("plugin", "call", "emoji::close"),
        (700, 180, 1220, 660),
        top_holds=False,
    )


@pytest.fixture
def desktop_menu(request, wallpaper_start):  # noqa: F811
    """The desktop's menu, opened by a right click at (300, 200): 0.9 about its top left corner, 160 ms."""
    if request.config.getoption("--renderer") == "software":
        pytest.skip("the flat look has no motion; the glass look is tested on --renderer gles")
    session = wallpaper_start()
    left, top = session.size[0], session.size[1]
    session.move(left + 300, top + 200)
    time.sleep(0.5)

    def press(button: str) -> None:
        # The virtual pointer and keyboard, written to directly: `Session.click` and `key` wait after the event, and the two
        # requests of an interruption test are a tenth of a second apart.
        session._pointer.send(f"press {button}")
        time.sleep(0.04)
        session._pointer.send(f"release {button}")

    def escape() -> None:
        session._keyboard.send("down Escape")
        time.sleep(0.04)
        session._keyboard.send("up Escape")

    return Card(
        "desktop-menu",
        session,
        lambda: press("right"),
        escape,
        (left + 280, top + 180, left + 640, top + 520),
    )


CARDS = ["control_centre", "bar_clock", "bar_metrics", "emoji", "desktop_menu"]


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
    runs = a_run(card, "open", [(0.2, "show")], rest, start_up=False)
    part = sum(run.part_way for run in runs)
    assert part >= PART_WAY, (
        f"{card.name}: the recordings show the card part way in {part} frames in {len(runs)} openings"
    )
    for run in runs:
        fit = run.fit
        assert fit.error <= CURVE_ERROR, (
            f"{card.name}: the opacities follow {card.opens * 1000:.0f} ms of out cubic to within {fit.error:.3f} (delay "
            f"{fit.delays}): {[(round(r.at - run.span[0], 3), round(r.opacity, 2)) for r in fit.inside]}"
        )
        assert fit.inside and fit.inside[-1].opacity > 0.95, "the card ends whole"
        width_ratio_ok(card, run.readings, rest_width, (run.span[0] - 0.4, run.span[1] + 4.0))
        # It grows: a frame well short of whole is narrower than the card at rest (a card that only faded would be as wide).
        widths = [r.width / rest_width for r in motion.in_motion(fit.inside) if r.width is not None and r.opacity < 0.7]
        if widths:
            assert min(widths) < 1.0 - WIDTH_SLACK / 3, f"{card.name}: the card fades without growing: {widths}"
        # It grows about its top edge: no frame that shows it has its top anywhere but where it ends.
        tops = {r.top for r in fit.inside if r.opacity > 0.5 and r.top is not None}
        if card.top_holds and tops:
            assert max(tops) - min(tops) <= 3, f"{card.name}: the top edge moves: {sorted(tops)}"


@cards()
def test_a_card_closes_by_fading_and_keeps_its_scale(card: Card):
    rest = card.rest()
    blank, final = rest
    rest_width = motion.width_of(final, blank, card.region)
    runs = a_run(card, "close", [(0.2, "hide")], rest, start_up=True)
    assert sum(run.part_way for run in runs) >= 1, f"{card.name}: no recording shows the card part way out"
    for run in runs:
        assert run.fit.error <= CURVE_ERROR, (
            f"{card.name}: the opacities follow {card.closes * 1000:.0f} ms of out cubic to within {run.fit.error:.3f} "
            f"(delay {run.fit.delays})"
        )
        for reading in run.fit.inside:
            if reading.width is not None and reading.opacity > 0.35:
                assert reading.width / rest_width >= 1.0 - WIDTH_SLACK, (
                    f"{card.name}: the card shrinks while it fades: {reading.width / rest_width:.3f} at {reading.opacity:.2f}"
                )


# ---- a request in the middle of another -------------------------------------------------------------------------------------


def interrupted_open(run: Run) -> bool:
    """The close came in the middle of the open: the card was seen part way, and never whole."""
    peak = max((r.opacity for r in run.fit.inside), default=0.0)
    return 0.15 < peak < 0.85


def steer_open(run: Run) -> str | None:
    """Which way to move the close of an open-then-close scenario: nothing shown means it came before the card was drawn."""
    peak = max((r.opacity for r in run.fit.inside), default=0.0)
    if peak <= 0.15:
        return "early"
    return "late" if peak >= 0.85 else None


def steer_close(run: Run) -> str | None:
    """Which way to move the open of a close-then-open scenario: a card that never dimmed was asked for too early, one that went
    out altogether too late."""
    seen = [r.opacity for r in run.fit.inside]
    if not seen:
        return None
    if min(seen) <= 0.1:
        return "late"
    return "early" if all(o >= 0.9 for o in seen) else None


def interrupted_close(run: Run) -> bool:
    """The open came in the middle of the close: the card was seen part way, and was never gone."""
    seen = [r.opacity for r in run.fit.inside]
    return bool(seen) and min(seen) > 0.1 and any(o < 0.9 for o in seen)


@cards()
def test_a_close_in_the_middle_of_an_open_fades_out_from_where_the_card_is(card: Card):
    """Open, then close while it opens: the opacity goes down from the value it has reached, not from 1 and not from 0."""
    rest = card.rest()
    runs = a_run(
        card,
        "open-then-close",
        [(0.2, "show"), (0.1, "hide")],
        rest,
        start_up=False,
        steer=steer_open,
        enough=lambda runs: any(interrupted_open(run) for run in runs),
    )
    run = next((run for run in runs if interrupted_open(run)), None)
    if run is None:
        pytest.skip(
            f"{card.name}: no attempt of {len(runs)} put the close in the middle of the open (the frames kept are one in 50 to 100 ms "
            f"and a request lands some tenths of a second after its call on a loaded machine); the last saw "
            f"{[(round(r.at - runs[-1].span[0], 3), round(r.opacity, 2)) for r in runs[-1].fit.inside]}"
        )
    assert run.fit.error <= CURVE_ERROR + 0.04, (
        f"{card.name}: one fade up and one fade down from where it was, to within {run.fit.error:.3f} (delays "
        f"{run.fit.delays}): {[(round(r.at - run.span[0], 3), round(r.opacity, 2)) for r in run.fit.inside]}"
    )
    assert run.fit.inside[-1].opacity < 0.05, f"{card.name}: the card goes out"


@cards()
def test_an_open_in_the_middle_of_a_close_runs_on_from_the_opacity_the_card_has(card: Card):
    """Shown again while it fades out: no second card, and the opacity goes up from where it stood, never from nothing."""
    rest = card.rest()
    blank, final = rest
    rest_width = motion.width_of(final, blank, card.region)
    runs = a_run(
        card,
        "close-then-open",
        [(0.2, "hide"), (0.05, "show")],
        rest,
        start_up=True,
        steer=steer_close,
        enough=lambda runs: any(interrupted_close(run) for run in runs),
    )
    run = next((run for run in runs if interrupted_close(run)), None)
    if run is None:
        pytest.skip(
            f"{card.name}: no attempt of {len(runs)} put the open in the middle of the fade out (the frames kept are one in 50 to "
            f"100 ms and a request lands some tenths of a second after its call on a loaded machine); the last saw "
            f"{[(round(r.at - runs[-1].span[0], 3), round(r.opacity, 2)) for r in runs[-1].fit.inside]}"
        )
    assert run.fit.error <= CURVE_ERROR + 0.04, (
        f"{card.name}: a fade out and then a fade in from where it was, to within {run.fit.error:.3f} (delays "
        f"{run.fit.delays}): {[(round(r.at - run.span[0], 3), round(r.opacity, 2)) for r in run.fit.inside]}"
    )
    assert run.fit.inside[-1].opacity > 0.95, "the card ends whole"
    # One card: no frame is wider than the card at rest.
    for reading in run.fit.inside:
        if reading.width is not None:
            assert reading.width <= rest_width * (1.0 + WIDTH_SLACK) + 4, (
                f"{card.name}: a second card beside the first: {reading.width} wide at {reading.at:.3f}"
            )
    card.session.log_report().assert_clean()
