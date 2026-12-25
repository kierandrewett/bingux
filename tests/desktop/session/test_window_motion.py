"""The motion of a window that is minimised, brought back, maximised and restored, in a real Gnoblin session
(design/surfaces/window-tools.md, "Window motion").

Each test starts its own headless Gnoblin with the dock, `window-tools` and the window frames, as the installed session runs them, and
the `window-state` block of `gnoblin/bingux.kdl` (which turns `maximize-motion` on). One pinned app, `alpha`, is a foot terminal; its
window is the one that moves.

What the motion is:

* Minimise and restore (`window-tools`, `motion.rs`): 400 ms on ease-out-expo, `1 - 2^(-10 t)`. The window's frame goes to the dock icon's
  rectangle (position and size) while it fades from 1 to 0; a restored window comes out of the icon at full opacity.
* Maximise and restore (`window-state`'s `maximize-motion`): 250 ms on ease-out cubic, `1 - (1 - t)^3`; the QML shell's curve was
  ease-out-quad, `1 - (1 - t)^2` (design/shell.md, "Gnoblin gaps"). The window's rectangle is what moves, so its frame follows it.

How a frame is read: a screenshot is taken by `grim`, which takes 100 ms or more, so several threads take screenshots one after the
other while the change runs, and each is stamped with the time it began and ended. A screenshot shows the screen at some moment inside
that interval, so the test holds the window's progress in it to the curve's values over the interval, a little widened (`SLACK`), and
not to one value. The progress is read from the box of what differs from a screenshot of the empty desktop: its top left corner for
the travel into the dock, its left and right edges for a maximise.

Differences from the QML shell that remain, each with its reason:

* The maximise curve is ease-out cubic, not ease-out-quad, and fullscreen plays no motion: Gnoblin's `maximize-motion` has one curve
  and takes no setting for it.
* The QML shell's compositor scaled the finished window's picture on a maximise; Gnoblin resizes the window each frame, so the client draws
  each size.
"""

from __future__ import annotations

import json
import stat
import threading
import time
from dataclasses import dataclass
from pathlib import Path

import numpy as np
import pytest
from bxdesktop import Session
from bxdesktop.session import SessionError
from bxdesktop.kdl import Block, SessionConfig, native_plugin, shipped_plugin

pytestmark = pytest.mark.needs_gnoblin

APP = "alpha"
# The room the title bar takes above a window's content: `Dim::TitleBar` (32) and the hairline under it (1).
BAR = 33
# The dock: 88 px high, 8 px over the bottom edge. A frame read for the box of a motion leaves its rows out: the dock is drawn over them.
DOCK_TOP_FROM_BOTTOM = 96
# How far a pixel of a screenshot may differ from the empty desktop and still be the same.
DIFFERENT = 40
# Fewer changed pixels than this are noise (a cursor, a dot), not a window.
NOISE = 400
# What a screenshot's time may be out by: the pointer's event to the compositor, and where inside the interval `grim` read the screen.
SLACK = 0.09
# What the progress read from pixels may be out by: the box of a window with its shadow, and the rounding of a scaled picture.
TOLERANCE = 0.12
SAMPLERS = 5
# How many times a motion is made again while no screenshot has caught the window part of the way.
ATTEMPTS = 8


def expo(t: float) -> float:
    t = min(1.0, max(0.0, t))
    return 1.0 if t >= 1.0 else 1.0 - 2.0 ** (-10.0 * t)


def cubic(t: float) -> float:
    t = min(1.0, max(0.0, t))
    return 1.0 - (1.0 - t) ** 3


MINIMISE_S, MAXIMISE_S = 0.4, 0.25


def desktop_entry(name: str) -> str:
    return (
        "[Desktop Entry]\nType=Application\n"
        f"Name={name.capitalize()}\nExec=foot -a {name} -T {name} sleep 600\n"
        f"Icon=utilities-terminal\nStartupWMClass={name}\n"
    )


LAUNCHER = """#!/bin/sh
# What launch-application.py does for the dock: starts the program of the desktop entry, detached.
export WAYLAND_DISPLAY={display}
while [ "$1" != "--" ]; do shift; done
shift
name="${{1%.desktop}}"
exec setsid -f foot -a "$name" -T "$name" sleep 600
"""

PREFERENCES = f'[desktop]\n[desktop.dock_apps]\npinned_apps = ["{APP}"]\norder = ["{APP}"]\n'


@pytest.fixture
def binaries(plugin_stack):
    found = {
        name: plugin_stack.shell_plugin(name)
        for name in ("bingux-shell-window-tools", "bingux-shell-window-frames", "bingux-shell-dock")
    }
    missing = [name for name, path in found.items() if path is None]
    if missing:
        pytest.skip(
            f"{', '.join(missing)} not built: `cargo build --manifest-path shell/Cargo.toml` and set BINGUX_SHELL_TARGET"
        )
    return found


@pytest.fixture
def start(request, plugin_stack, artifact_root, binaries):
    """A function that starts the session; every session it made is stopped afterwards."""
    sessions: list[Session] = []

    def start(*, reduced: bool = False) -> Session:
        state = shipped_plugin("window-state", Path("/unused/window-state.so"))
        plugins = (
            shipped_plugin("bingux-window-frames", binaries["bingux-shell-window-frames"]),
            Block("window-state", tuple(setting for setting in state.settings if setting[0] != "path")),
            native_plugin("window-tools", binaries["bingux-shell-window-tools"]),
            native_plugin("dock", binaries["bingux-shell-dock"]),
        )
        blocks = (Block("appearance", (("reduced-motion", True),)),) if reduced else ()
        config = SessionConfig(renderer=request.config.getoption("--renderer"), plugins=plugins, blocks=blocks)
        label = f"window-motion-{request.node.name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            env={"BINGUX_APP_LAUNCHER_HELPER": "/tmp/bin/launch-app"},
            home_files={
                f".local/share/applications/{APP}.desktop": desktop_entry(APP),
                ".config/bingux/bingux.toml": PREFERENCES,
            },
        )
        sessions.append(session)
        session.start()
        helper = session.root / "tmp" / "bin" / "launch-app"
        helper.parent.mkdir(parents=True, exist_ok=True)
        helper.write_text(LAUNCHER.format(display=session.display))
        helper.chmod(helper.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
        for name in ("bingux-window-frames", "window-tools", "dock"):
            session.wait_until(
                lambda name=name: plugin_state(session, name) == "running", 30, f"the {name} plugin to run"
            )
        return session

    yield start
    for session in sessions:
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


def plugin_state(session: Session, name: str) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == name), {}).get("state")


def call(session: Session, export: str, *args: str) -> dict:
    """What an export of a plugin answers, as a JSON object."""
    answer = session.gnoblinctl("--json", "plugin", "call", export, *args).strip()
    value = json.loads(answer)
    if isinstance(value, dict):
        value = next((inner for inner in value.values() if isinstance(inner, str)), answer)
    return json.loads(value) if isinstance(value, str) else value


def frame_of(session: Session, client) -> dict | None:
    return next(
        (
            frame
            for frame in call(session, "window-frames::status")["frames"]
            if frame["app_id"] == client.window["app_id"]
        ),
        None,
    )


def window_of(session: Session, client) -> dict:
    return next(window for window in session.windows() if window["id"] == client.window["id"])


def button_point(session: Session, client, at: int) -> tuple[int, int]:
    """The middle of title bar button `at` (0 minimise, 1 maximise, 2 close) as the compositor holds it."""
    window, frame = window_of(session, client), frame_of(session, client)
    button = frame["buttons"][at]
    return int(window["x"] + button["x"] + button["width"] / 2), int(
        window["y"] - BAR + button["y"] + button["height"] / 2
    )


def place(session: Session, x: int, y: int, width: int, height: int, opacity: float | None = None) -> None:
    """A rule that opens the app floating with its content at (x, y), and with `opacity` while it matches."""
    config = session.root / "home" / ".config" / "gnoblin" / "config.kdl"
    text = config.read_text()
    extra = f"        opacity {opacity}\n" if opacity is not None else ""
    rule = f'    rule "place-{APP}" {{\n        match app-id="{APP}"\n        position {x} {y - BAR}\n        size {width} {height}\n{extra}    }}\n'
    if "window-rules {\n" in text:
        text = text.replace("window-rules {\n", "window-rules {\n" + rule, 1)
    else:
        text += "\nwindow-rules {\n" + rule + "}\n"
    config.write_text(text)
    session.gnoblinctl("config", "reload")
    time.sleep(0.8)


@dataclass
class Sample:
    began: float
    ended: float
    shot: object


def sampled(session: Session, act, after: float) -> tuple[list[Sample], float]:
    """Screenshots taken one after the other by `SAMPLERS` threads from before `act` until `after` seconds past it. `act` returns the
    time (`time.monotonic()`) at which the change was asked for."""
    samples: list[Sample] = []
    done = threading.Event()
    lock = threading.Lock()

    def grab(number: int) -> None:
        time.sleep(0.02 * number)
        while not done.is_set():
            began = time.monotonic()
            try:
                shot = session.capture(f"grim-motion-{number}", level=1)
            except SessionError:
                continue  # grim sometimes fails to copy an output under load: that screenshot is not taken
            ended = time.monotonic()
            with lock:
                samples.append(Sample(began, ended, shot))

    threads = [threading.Thread(target=grab, args=(number,)) for number in range(SAMPLERS)]
    for thread in threads:
        thread.start()
    try:
        time.sleep(0.25)
        asked = act()
        time.sleep(after)
    finally:
        done.set()
        for thread in threads:
            thread.join()
    return sorted(samples, key=lambda sample: sample.began), asked


def keep(session: Session, name: str, samples: list[Sample], asked: float) -> None:
    """Keeps the screenshots of a motion in the artefact directory, named by when each began, for whoever reads a failure."""
    from PIL import Image

    folder = session.artefacts / "motion"
    folder.mkdir(parents=True, exist_ok=True)
    for sample in samples:
        Image.fromarray(sample.shot.pixels).save(folder / f"{name}-{sample.began - asked:+.3f}.png")


def box(shot, empty, region: tuple[int, int, int, int]) -> tuple[int, int, int, int] | None:
    """The box of what differs from the empty desktop in `region`: left, top, right, bottom. None when next to nothing does."""
    left, top, right, bottom = region
    difference = np.abs(
        shot.pixels[top:bottom, left:right].astype(np.int16) - empty.pixels[top:bottom, left:right].astype(np.int16)
    )
    mask = difference.max(axis=2) > DIFFERENT
    if int(mask.sum()) < NOISE:
        return None
    rows, columns = np.flatnonzero(mask.any(axis=1)), np.flatnonzero(mask.any(axis=0))
    return left + int(columns[0]), top + int(rows[0]), left + int(columns[-1]) + 1, top + int(rows[-1]) + 1


def above_dock(session: Session) -> tuple[int, int, int, int]:
    _, _, width, height = session.size
    return 0, 0, width, height - DOCK_TOP_FROM_BOTTOM - 4


@dataclass
class Scene:
    session: Session
    client: object
    window_id: str
    empty: object
    rest: tuple[int, int, int, int]
    icon: dict

    @property
    def region(self) -> tuple[int, int, int, int]:
        return above_dock(self.session)

    def button(self, at: int) -> tuple[int, int]:
        return button_point(self.session, self.client, at)

    def click_button(self, at: int) -> float:
        """A real click on a title bar button; the time just before the button came up, which is when the window is asked."""
        session = self.session
        session.move(*self.button(at), settle=0.2)
        session._pointer.send("press left")
        time.sleep(0.08)
        asked = time.monotonic()
        session._pointer.send("release left")
        return asked

    def click_tile(self) -> float:
        session = self.session
        x, y = tile_point(session)
        session.move(x, y, settle=0.2)
        session._pointer.send("press left")
        time.sleep(0.08)
        asked = time.monotonic()
        session._pointer.send("release left")
        return asked

    def minimised(self) -> bool:
        return bool(frame_of(self.session, self.client) and frame_of(self.session, self.client).get("minimised"))

    def maximised(self) -> bool:
        frame = frame_of(self.session, self.client)
        return bool(frame and frame.get("maximised"))

    def wait(self, check, what: str, timeout: float = 10.0) -> None:
        self.session.wait_until(check, timeout, what)
        time.sleep(0.7)


def tile_point(session: Session) -> tuple[int, int]:
    """The middle of the one pinned tile: the dock is centred at the bottom of the output and its row is one tile (72 px) wide."""
    _, _, width, height = session.size
    return width // 2, height - 8 - 44


@pytest.fixture
def scene(start):
    return lambda reduced=False, opacity=None: make_scene(start(reduced=reduced), opacity)


def make_scene(session: Session, opacity: float | None = None) -> Scene:
    place(session, 300, 200, 500, 320, opacity)
    client = session.launch(
        ["foot", "-T", APP, "-a", APP, "-W", "50x14", "-o", "resize-by-cells=no", "sleep", "600"], title=APP
    )
    session.wait_until(
        lambda: next((w for w in session.windows() if w["id"] == client.window["id"] and w.get("focused")), None),
        10,
        "the window to take focus",
    )
    session.wait_until(
        lambda: (frame := frame_of(session, client)) is not None and frame["bar"] and frame["chrome"] > 0,
        60,
        "the window to have a frame",
    )
    time.sleep(1.0)
    scene = Scene(session, client, str(client.window["id"]), None, (0, 0, 0, 0), {})
    # The empty desktop: the window minimised, with the dock as it is then.
    session.move(*scene.button(0), settle=0.2)
    session.click()
    scene.wait(lambda: scene.minimised(), "the window to be minimised")
    scene.empty = session.capture()
    session.screenshot("empty")
    # The dock names a window by its node in the compositor's tree, which is not the number `gnoblinctl window list` shows.
    scene.window_id = next(w["id"] for w in call(session, "dock::windows")["windows"] if w["appId"] == APP)
    scene.icon = call(session, "dock::tile", scene.window_id)
    assert scene.icon.get("ok") is True, f"the dock has no icon for the window {scene.window_id}: {scene.icon}"
    scene.click_tile()
    scene.wait(lambda: not scene.minimised(), "the window to come back")
    shot = session.capture()
    rest = box(shot, scene.empty, scene.region)
    assert rest is not None, "the window is not on the screen"
    session.screenshot("rest")
    scene.rest = rest
    return scene


def travel(scene: Scene, shot) -> float | None:
    """How far a ghost has gone from the window's place towards the dock icon, from the top left of its box: 0 at its place, 1 at the icon's."""
    found = box(shot, scene.empty, scene.region)
    if found is None:
        return None
    (x0, y0), (rest_x, rest_y) = found[:2], scene.rest[:2]
    icon_x, icon_y = scene.icon["x"], scene.icon["y"]
    return ((x0 - rest_x) / (icon_x - rest_x) + (y0 - rest_y) / (icon_y - rest_y)) / 2


def window_box(scene: Scene, shot) -> tuple[int, int, int, int] | None:
    return box(shot, scene.empty, scene.region)


def describe(samples: list[Sample], asked: float, progress) -> str:
    return ", ".join(
        f"[{sample.began - asked:+.2f}..{sample.ended - asked:+.2f}: "
        + ("-" if (value := progress(sample.shot)) is None else f"{value:.2f}")
        + "]"
        for sample in samples
    )


# How late the change may start, in seconds: the click goes to the compositor, to the plugin that sees the flag change, and the first
# frame of the ghost is drawn at the next one. On a loaded machine that is up to a few frames.
LATENCY = 0.35
# A screenshot that took longer than this tells nothing about when in it the screen was read.
LONGEST = 0.8


def assert_on_the_curve(
    samples: list[Sample], asked: float, progress, curve, seconds: float, label: str, *, rising: bool
) -> list[float]:
    """Holds every screenshot that shows the window part of the way to the curve over the time the screenshot took, and returns the
    progress values the part-way ones read.

    `rising`: the progress goes from 0 to 1 (a minimise); otherwise from 1 to 0. The change starts some time after it was asked for
    (`LATENCY` at most): the curve is held to the screenshots for the one delay at which all of them fit, so the shape and the length
    are tested, not how quickly a loaded machine starts. A screenshot that took over `LONGEST` seconds is left out."""
    points = []
    for sample in samples:
        if sample.ended < asked - SLACK or sample.ended - sample.began > LONGEST:
            continue
        value = progress(sample.shot)
        if value is not None:
            points.append((sample, value))

    def violations(delay: float) -> list[str]:
        found = []
        for sample, value in points:
            low = curve((sample.began - asked - delay - SLACK) / seconds)
            high = curve((sample.ended - asked - delay + SLACK) / seconds)
            low, high = (low, high) if rising else (1.0 - high, 1.0 - low)
            if not low - TOLERANCE <= value <= high + TOLERANCE:
                found.append(
                    f"at {sample.began - asked:+.3f}..{sample.ended - asked:+.3f} s the progress is {value:.2f}, the curve has "
                    f"{low:.2f}..{high:.2f} there"
                )
        return found

    delays = [step / 100 for step in range(0, round(LATENCY * 100) + 1, 2)]
    best = min(delays, key=lambda delay: (len(violations(delay)), delay))
    found = violations(best)
    assert not found, (
        f"{label}: with the change starting {best:.2f} s late, {len(found)} screenshot(s) are off the curve: {'; '.join(found)}; "
        f"every sample: {describe([sample for sample, _ in points], asked, progress)}"
    )
    return [value for _, value in points if 0.08 < value < 0.92]


def test_a_minimise_from_the_button_goes_into_the_dock_icon_on_ease_out_expo_over_400_ms(scene):
    scene = scene()
    session = scene.session
    progress = lambda shot: travel(scene, shot)  # noqa: E731
    # A screenshot that lands inside the 400 ms is a matter of luck on a renderer whose screenshots take half a second, so the
    # window is brought back and minimised again, up to `ATTEMPTS` times, until one does.
    for attempt in range(ATTEMPTS):
        samples, asked = sampled(session, lambda: scene.click_button(0), 1.2)
        keep(session, f"minimise-{attempt}", samples, asked)
        # The start: before the click the window is where it was.
        before = [sample for sample in samples if sample.ended < asked - 0.05]
        assert before, "no screenshot was taken before the click"
        assert abs(progress(before[-1].shot) or 0.0) < 0.03, "the window was not at its place before the click"
        # The middle: a screenshot that began after the click shows the window part of the way, along the curve.
        middle = assert_on_the_curve(samples, asked, progress, expo, MINIMISE_S, "minimise", rising=True)
        # It does not dawdle: ease-out-expo is 0.85 of the way in 0.28 s, so a screenshot that began that long after the latest start
        # shows the window nearly in the dock.
        late = [
            sample for sample in samples if sample.began > asked + LATENCY + 0.3 and progress(sample.shot) is not None
        ]
        assert all(progress(sample.shot) > 0.85 for sample in late), describe(samples, asked, progress)
        # The end: nothing of the window is left, the ghost is gone and the window is minimised.
        ended = [sample for sample in samples if sample.began > asked + MINIMISE_S + 0.25]
        assert ended, "no screenshot was taken after the motion"
        assert all(window_box(scene, sample.shot) is None for sample in ended), (
            "something of the window is still on the screen"
        )
        scene.wait(lambda: scene.minimised(), "the window to be minimised")
        if middle:
            break
        scene.click_tile()
        scene.wait(lambda: not scene.minimised(), "the window to come back")
    else:
        pytest.fail(
            f"no screenshot caught the window part of the way into the dock: {describe(samples, asked, progress)}"
        )
    session.log_report().assert_clean()


def test_a_restore_from_the_dock_comes_out_of_the_icon_on_ease_out_expo_over_400_ms(scene):
    scene = scene()
    session = scene.session
    progress = lambda shot: travel(scene, shot)  # noqa: E731
    scene.click_button(0)
    scene.wait(lambda: scene.minimised(), "the window to be minimised")
    # A restore starts at the icon (1) and ends at the window's place (0).
    for attempt in range(8):
        samples, asked = sampled(session, lambda: scene.click_tile(), 1.2)
        keep(session, f"restore-{attempt}", samples, asked)
        scene.wait(lambda: not scene.minimised(), "the window to be restored")
        middle = assert_on_the_curve(samples, asked, progress, expo, MINIMISE_S, "restore", rising=False)
        if middle:
            break
        # The motion is quick at the start of a minimise and at the end of a restore: put the window away and try again.
        scene.click_button(0)
        scene.wait(lambda: scene.minimised(), "the window to be minimised")
    else:
        pytest.fail(
            f"no screenshot caught the window part of the way out of the dock: {describe(samples, asked, progress)}"
        )
    # The end: the window is at its place, as it was, and nothing else is on the screen.
    assert window_box(scene, samples[-1].shot) is not None
    end = window_box(scene, samples[-1].shot)
    assert all(abs(a - b) <= 4 for a, b in zip(end, scene.rest, strict=True)), (
        f"the window ended at {end}, not {scene.rest}"
    )
    assert not scene.minimised()
    session.log_report().assert_clean()


def test_the_key_that_brings_back_the_last_minimised_window_plays_the_same_motion(scene):
    scene = scene()
    session = scene.session
    progress = lambda shot: travel(scene, shot)  # noqa: E731
    scene.click_button(0)
    scene.wait(lambda: scene.minimised(), "the window to be minimised")
    for attempt in range(8):
        samples, asked = sampled(session, lambda: press_key(session), 1.2)
        keep(session, f"restore-key-{attempt}", samples, asked)
        scene.wait(lambda: not scene.minimised(), "the key to bring the window back")
        middle = assert_on_the_curve(samples, asked, progress, expo, MINIMISE_S, "restore by key", rising=False)
        if middle:
            break
        scene.click_button(0)
        scene.wait(lambda: scene.minimised(), "the window to be minimised")
    else:
        pytest.fail(
            f"no screenshot caught the window part of the way out of the dock: {describe(samples, asked, progress)}"
        )
    session.log_report().assert_clean()


def press_key(session: Session) -> float:
    """Presses the key that brings back the last minimised window; the time just before, as the program that sends it takes a while."""
    asked = time.monotonic()
    session.key("Super_L", "Shift_L", "h", settle=0.0)
    return asked


def extent(scene: Scene, shot) -> float | None:
    """How far a window has grown from its place to the whole output: the mean of how far its left and right edges have gone."""
    found = window_box(scene, shot)
    if found is None:
        return None
    _, _, width, _ = scene.session.size
    left_room, right_room = scene.rest[0], width - scene.rest[2]
    grown_left, grown_right = scene.rest[0] - found[0], found[2] - scene.rest[2]
    # The client may not have drawn the new size yet, which leaves the picture a little narrower than the window was: that is not grown.
    return max(0.0, (grown_left / left_room + grown_right / right_room) / 2)


def test_the_maximise_and_restore_buttons_grow_and_shrink_the_window_over_250_ms_on_an_ease_out_curve(scene):
    scene = scene()
    session = scene.session
    progress = lambda shot: extent(scene, shot)  # noqa: E731
    # Part-way screenshots are a matter of luck (see the minimise test): the window is put back and the change made again.
    for attempt in range(ATTEMPTS):
        samples, asked = sampled(session, lambda: scene.click_button(1), 1.0)
        keep(session, f"maximise-{attempt}", samples, asked)
        session.wait_until(lambda: scene.maximised(), 10, "the window to be maximised")
        before = [sample for sample in samples if sample.ended < asked - 0.05]
        assert before and abs(progress(before[-1].shot) or 0.0) < 0.03, (
            "the window was not at its place before the click"
        )
        middle = assert_on_the_curve(samples, asked, progress, cubic, MAXIMISE_S, "maximise", rising=True)
        end = progress(samples[-1].shot)
        assert end is not None and end > 0.97, f"the window did not end maximised: {end}"
        time.sleep(0.5)
        if middle:
            break
        scene.click_button(1)
        session.wait_until(lambda: not scene.maximised(), 10, "the window to be restored")
        time.sleep(0.7)
    else:
        pytest.fail(
            f"no screenshot caught the window part of the way to maximised: {describe(samples, asked, progress)}"
        )
    # And back.
    for attempt in range(ATTEMPTS):
        samples, asked = sampled(session, lambda: scene.click_button(1), 1.0)
        keep(session, f"unmaximise-{attempt}", samples, asked)
        session.wait_until(lambda: not scene.maximised(), 10, "the window to be restored")
        middle = assert_on_the_curve(samples, asked, progress, cubic, MAXIMISE_S, "unmaximise", rising=False)
        end = progress(samples[-1].shot)
        assert end is not None and abs(end) < 0.03, f"the window did not end at its place: {end}"
        if middle:
            break
        time.sleep(0.5)
        scene.click_button(1)
        session.wait_until(lambda: scene.maximised(), 10, "the window to be maximised")
        time.sleep(0.7)
    else:
        pytest.fail(f"no screenshot caught the window part of the way back: {describe(samples, asked, progress)}")
    session.log_report().assert_clean()


def test_with_reduced_motion_every_change_is_instant(scene):
    scene = scene(reduced=True)
    session = scene.session
    tolerance = 0.03
    # Minimise: after the click there is never a window part of the way into the dock.
    samples, asked = sampled(session, lambda: scene.click_button(0), 1.0)
    for sample in samples:
        value = travel(scene, sample.shot)
        assert value is None or value < tolerance or value > 1 - tolerance, (
            f"a part-way window at {sample.began - asked:+.2f} s: {describe(samples, asked, lambda shot: travel(scene, shot))}"
        )
    scene.wait(lambda: scene.minimised(), "the window to be minimised")
    # Half a second after the click there is no window at all (with motion, a ghost is on its way for 0.4 s).
    assert all(window_box(scene, sample.shot) is None for sample in samples if sample.began > asked + 0.5), (
        "the window was still drawn half a second after the minimise"
    )
    # Restore: the window is at its place in the first screenshot that shows it, never smaller.
    samples, asked = sampled(session, lambda: scene.click_tile(), 1.0)
    for sample in samples:
        found = window_box(scene, sample.shot)
        assert found is None or all(abs(a - b) <= 4 for a, b in zip(found, scene.rest, strict=True)), (
            f"a part-way window at {sample.began - asked:+.2f} s: {found}"
        )
    scene.wait(lambda: not scene.minimised(), "the window to be restored")
    # Maximise and restore: the window is the whole output or its place, never in between.
    samples, asked = sampled(session, lambda: scene.click_button(1), 1.0)
    for sample in samples:
        value = extent(scene, sample.shot)
        assert value is None or value < tolerance or value > 1 - tolerance, (
            f"a part-way window at {sample.began - asked:+.2f} s: {value:.2f}"
        )
    scene.wait(lambda: scene.maximised(), "the window to be maximised")
    session.log_report().assert_clean()


def test_a_window_with_a_rule_opacity_comes_back_at_that_opacity(scene):
    scene = scene(opacity=0.9)
    session = scene.session
    # A pixel inside the window's content, well clear of the text: with 0.9 it is the window's colour mixed with the desktop's.
    x, y = scene.rest[0] + 60, scene.rest[3] - 60
    before = session.capture().pixels[y, x].astype(int)
    scene.click_button(0)
    scene.wait(lambda: scene.minimised(), "the window to be minimised")
    scene.click_tile()
    scene.wait(lambda: not scene.minimised(), "the window to come back")
    after = session.capture().pixels[y, x].astype(int)
    assert np.abs(before - after).max() <= 2, f"the window came back at another opacity: {before} then {after}"
    session.log_report().assert_clean()
