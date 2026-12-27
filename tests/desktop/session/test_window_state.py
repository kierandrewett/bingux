"""What a window does when its state changes, in a real Gnoblin session of the shell's plugins: where a new window first shows,
how it is minimised and how it is maximised and restored (design/surfaces/window-tools.md, "Window state").

Each test starts its own headless Gnoblin with what the installed session runs around a window: the wallpaper (a solid picture, so
a window is what is not that colour), the top bar and the dock (the room they reserve is what `safe-areas` takes off the work area),
`window-tools`, the title bars of `bingux-window-frames` and the `window-state` block of `gnoblin/bingux.kdl`. One pinned app,
`alpha`, is a foot terminal; its window is the one a test changes.

What is read, and how:

* Where a new window shows: `session.frame_recorder()` (`bxdesktop/frames.py`, `tests/lib/frame-recorder.c`) is a client in the session
  that asks the compositor for the output's latest frame again and again and keeps each frame that differs from the one before. A
  screenshot by `grim` takes half a second on a loaded machine and misses a window that shows for one frame in the wrong place; every
  frame the compositor presents is in the recording, and the first frame that shows the window must show it where it stays.
* The dock's dot: the pixels of the strip under the tile, as a person sees it. A window in front is the 16 px accent pill; a window that
  is not is a 6 px muted dot (`design/surfaces/dock.md`, "A minimised window").
* A window's state: what the compositor says (`window-frames::status`, which reads the window's own `minimised` and `maximised`), not what
  the test asked for.
* A maximise: the edges of the title bar in each recorded frame, against the curve of the QML shell's session, 250 ms on ease-out-quad
  (`1 - (1 - t)^2`). Recorded frames on a machine this loaded are one every 50 to 100 ms, so each frame is held to the curve over the
  bracket it was presented in (the curve's own values are proved to the millisecond in Gnoblin's `window-state` tests).
"""

from __future__ import annotations

import json
import stat
import time
from dataclasses import dataclass
from pathlib import Path

import numpy as np
import pytest
from bxdesktop import Session, backdrop, dock_dots
from bxdesktop.dock_dots import saturation
from bxdesktop.frames import Frames
from bxdesktop.kdl import Block, SessionConfig, native_plugin, shipped_plugin
from PIL import Image

pytestmark = pytest.mark.needs_gnoblin

APP = "alpha"
WIDTH, HEIGHT = 1280, 720
# The room the top bar reserves, and the room the dock reserves along the bottom edge (design/surfaces/dock.md).
TOP_BAR, DOCK_ROOM = 32, 104
# The room the title bar takes above a window's content: `Dim::TitleBar` (32) and the hairline under it (1).
BAR = 33
# The dock's surface is 88 px high, 8 px over the bottom edge: a frame read for a window leaves those rows out.
DOCK_TOP_FROM_BOTTOM = 96
# How far a pixel may differ from the empty desktop and still be the same, and how few changed pixels are noise (a cursor, a dot).
DIFFERENT = 40
NOISE = 400
# What a frame's bracket may be out by: the time between the compositor drawing a frame and the recorder's request for the one before.
SLACK = 0.02
# What a progress read from pixels may be out by: the box of a window with its shadow, and the rounding of a scaled picture.
TOLERANCE = 0.12
# How late a change may start, in seconds: the click goes to the compositor and to the plugin that reacts to it.
LATENCY = 0.6
# How many times a motion is made again while too few frames were presented in it.
ATTEMPTS = 12
MAXIMISE_S = 0.25
# A window's first frames may not show it further than this from where it stays (the shadow is not counted: it is under `DIFFERENT`).
PLACE_TOLERANCE = 6
# A frame that shows less than this share of the settled window's strength has nothing of the window in it yet.
FAINT = 0.08
# The least width of the dock's dot strip that is the focused window's 16 px pill, and the most that is a 6 px dot.
PILL_COLUMNS, DOT_COLUMNS = 12, 8


def quad(t: float) -> float:
    t = min(1.0, max(0.0, t))
    return 1.0 - (1.0 - t) ** 2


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

SHORTCUTS = 'shortcuts {\n    minimise binding="Super+h" call="window-state::minimise"\n}\n'


@pytest.fixture
def libraries(plugin_stack):
    found = {
        name: plugin_stack.shell_plugin(f"bingux-shell-{name}")
        for name in ("top-bar", "dock", "window-tools", "window-frames")
    }
    missing = [name for name, path in found.items() if path is None]
    if missing:
        pytest.skip(f"not built: {', '.join(missing)} (`cargo build --manifest-path shell/Cargo.toml`)")
    return found


@pytest.fixture
def start(request, plugin_stack, artifact_root, libraries):
    """A function that starts the desktop; every session it made is stopped afterwards."""
    sessions: list[Session] = []

    def start(*, reduced: bool = False) -> Session:
        state = shipped_plugin("window-state", Path("/unused/window-state.so"))
        plugins = (
            Block("safe-areas", switch=True),
            backdrop.plugin(plugin_stack),
            native_plugin("top-bar", libraries["top-bar"]),
            native_plugin("dock", libraries["dock"]),
            native_plugin("window-tools", libraries["window-tools"]),
            shipped_plugin("bingux-window-frames", libraries["window-frames"]),
            Block("window-state", tuple(setting for setting in state.settings if setting[0] != "path")),
        )
        blocks = (Block("appearance", (("reduced-motion", True),)),) if reduced else ()
        config = SessionConfig(renderer=request.config.getoption("--renderer"), plugins=plugins, blocks=blocks)
        label = f"window-state-{request.node.name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            env={"BINGUX_APP_LAUNCHER_HELPER": "/tmp/bin/launch-app"},
        )
        session.home_files = {
            f".local/share/applications/{APP}.desktop": desktop_entry(APP),
            ".config/bingux/bingux.toml": (
                f'[desktop]\nwallpaper = "{session.home}/{backdrop.PICTURE}"\n'
                f'[desktop.dock_apps]\npinned_apps = ["{APP}"]\norder = ["{APP}"]\n'
            ),
            **backdrop.HOME_FILES,
        }
        sessions.append(session)
        session.start()
        output = session._objects("output")[0]["id"]
        session.gnoblinctl("output", "call", str(output), "apply", f"mode={WIDTH}x{HEIGHT}@60.000", "scale=1")
        session.relayout()
        helper = session.root / "tmp" / "bin" / "launch-app"
        helper.parent.mkdir(parents=True, exist_ok=True)
        helper.write_text(LAUNCHER.format(display=session.display))
        helper.chmod(helper.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
        for name in ("top-bar", "dock", "window-tools", "bingux-window-frames", "wallpaper"):
            session.wait_until(
                lambda name=name: plugin_state(session, name) == "running", 30, f"the {name} plugin to run"
            )
        backdrop.show(session)
        session.wait_until(lambda: not session.capture().is_blank((0, 0, WIDTH, TOP_BAR)), 30, "the bar to be drawn")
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
    """The title bar's facts about the window, which it reads from the compositor's own window: `minimised`, `maximised`, the buttons."""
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


def tile_point() -> tuple[int, int]:
    """The middle of the one pinned tile: the dock is centred at the bottom of the output and its row is one tile (72 px) wide."""
    return WIDTH // 2, HEIGHT - 8 - 44


def gap(shot, empty, region: tuple[int, int, int, int]):
    """How far each pixel of `region` is from the empty desktop: the largest difference of its channels."""
    left, top, right, bottom = region
    difference = np.abs(
        shot.pixels[top:bottom, left:right].astype(np.int16) - empty.pixels[top:bottom, left:right].astype(np.int16)
    )
    return difference.max(axis=2)


def box(
    shot, empty, region: tuple[int, int, int, int], threshold: float = DIFFERENT
) -> tuple[int, int, int, int] | None:
    """The box of what differs from the empty desktop in `region` by more than `threshold`: left, top, right, bottom. None when next
    to nothing does."""
    mask = gap(shot, empty, region) > threshold
    if int(mask.sum()) < NOISE:
        return None
    left, top = region[0], region[1]
    rows, columns = np.flatnonzero(mask.any(axis=1)), np.flatnonzero(mask.any(axis=0))
    return left + int(columns[0]), top + int(rows[0]), left + int(columns[-1]) + 1, top + int(rows[-1]) + 1


def strength(shot, empty, region: tuple[int, int, int, int]) -> float:
    """How much of itself a window shows in `region` on average: what a window part of the way through its fade in shows, in the
    units of the same region of the whole window."""
    return float(gap(shot, empty, region).mean())


# The part of the output a window is looked for in: under the bar and over the dock.
BELOW_THE_BAR = (0, TOP_BAR, WIDTH, HEIGHT - DOCK_TOP_FROM_BOTTOM - 4)


def dot_strip(session: Session) -> tuple[int, list[int]] | None:
    """The strip of window dots under the tile as pixels show it (`bxdesktop.dock_dots`)."""
    return dock_dots.dot_strip(session.capture(), *tile_point())


def place(session: Session, x: int, y: int, width: int, height: int) -> None:
    """A rule that opens the app floating with its content at (x, y)."""
    config = session.root / "home" / ".config" / "gnoblin" / "config.kdl"
    text = config.read_text()
    rule = f'    rule "place-{APP}" {{\n        match app-id="{APP}"\n        position {x} {y - BAR}\n        size {width} {height}\n    }}\n'
    if "window-rules {\n" in text:
        text = text.replace("window-rules {\n", "window-rules {\n" + rule, 1)
    else:
        text += "\nwindow-rules {\n" + rule + "}\n"
    config.write_text(text)
    session.gnoblinctl("config", "reload")
    time.sleep(0.8)


def open_window(session: Session, *arguments: str):
    """Starts the app and waits until its window has a title bar that has drawn its buttons."""
    client = session.launch(["foot", "-T", APP, "-a", APP, *arguments, "sleep", "600"], title=APP)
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
    return client


def sampled(session: Session, act, after: float) -> tuple[Frames, float]:
    """Every frame presented from before `act` until `after` seconds past it. `act` returns the time (`time.monotonic()`) at which the
    change was asked for."""
    recorder = session.frame_recorder()
    recorder.start()
    try:
        time.sleep(0.25)
        asked = act()
        time.sleep(after)
    finally:
        frames = recorder.stop()
    return frames, asked


def keep(session: Session, name: str, frames: Frames, asked: float) -> None:
    """Keeps the frames of a recording in the artefact directory, named by when each was presented, for whoever reads a failure."""
    folder = session.artefacts / "frames"
    folder.mkdir(parents=True, exist_ok=True)
    for frame in frames:
        Image.fromarray(frame.shot.pixels).save(folder / f"{name}-{frame.end - asked:+.3f}.png", compress_level=1)


def click(session: Session, x: int, y: int) -> float:
    """A real click; the time just before the button came up, which is when the change is asked for."""
    session.move(x, y, settle=0.2)
    session._pointer.send("press left")
    time.sleep(0.08)
    asked = time.monotonic()
    session._pointer.send("release left")
    return asked


@dataclass
class Scene:
    session: Session
    client: object

    def minimised(self) -> bool:
        frame = frame_of(self.session, self.client)
        return bool(frame and frame.get("minimised"))

    def maximised(self) -> bool:
        frame = frame_of(self.session, self.client)
        return bool(frame and frame.get("maximised"))

    def button(self, at: int) -> tuple[int, int]:
        """Where title bar button `at` is, once the frame has drawn its buttons for the window's present size."""
        points: list[tuple[int, int]] = []

        def steady() -> tuple[int, int] | None:
            points.append(button_point(self.session, self.client, at))
            if len(points) >= 2 and points[-1] == points[-2]:
                return points[-1]
            return None

        return self.session.wait_until(steady, 10, "the title bar buttons to be where they stay", interval=0.3)

    def click_button(self, at: int) -> float:
        return click(self.session, *self.button(at))

    def click_tile(self) -> float:
        return click(self.session, *tile_point())

    def wait(self, check, what: str, timeout: float = 10.0) -> None:
        self.session.wait_until(check, timeout, what)
        time.sleep(0.7)


# -- D4: where a new window first shows ------------------------------------------------------------------------------------------


def shown_where_it_stays(session: Session, *arguments: str) -> None:
    """Opens a window and holds every frame that shows any of it to the place it stays at: inside the work area, which is the output
    less the bar and the dock's room, with no frame that shows it somewhere else first."""
    empty = session.settled()
    recorder = session.frame_recorder()
    recorder.start()
    try:
        client = open_window(session, *arguments)
        time.sleep(1.0)
    finally:
        frames = recorder.stop()
    rest = session.capture()
    final = box(rest, empty, BELOW_THE_BAR)
    session.screenshot("rest")
    assert final is not None, "the window is not on the screen"
    left, top, right, bottom = final
    assert left >= 0 and right <= WIDTH, f"the window ends at x {left}..{right}, outside the output"
    assert top >= TOP_BAR, f"the window's title bar is under the bar: it starts at y {top}"
    assert bottom <= HEIGHT - DOCK_ROOM, (
        f"the window reaches y {bottom}, into the dock's room (from {HEIGHT - DOCK_ROOM})"
    )
    # A window fades in as it maps, and a frame part of the way through the fade shows the window faintly, in the place it is drawn
    # at: its box is read with the difference that counts scaled by how much of itself the window shows, so a faint window at its
    # place is the same box as a whole one, and one drawn elsewhere is not.
    inner = (left + (right - left) // 4, top + BAR + 8, right - (right - left) // 4, bottom - 8)
    whole = strength(rest, empty, inner)
    assert whole > 0, f"the settled window shows nothing of itself in {inner}"
    wrong = []
    shown = 0
    for frame in frames:
        opacity = min(1.0, strength(frame.shot, empty, inner) / whole)
        if opacity < FAINT:
            continue
        found = box(frame.shot, empty, BELOW_THE_BAR, DIFFERENT * opacity)
        if found is None:
            continue
        shown += 1
        if not all(abs(a - b) <= PLACE_TOLERANCE for a, b in zip(found, final, strict=True)):
            wrong.append(f"#{frame.id} shows it at {found} at {opacity:.2f} of its strength, it stays at {final}")
    keep(session, "open", frames, time.monotonic())
    assert shown, "no recorded frame shows the window"
    assert not wrong, (
        f"{len(wrong)} of the {shown} frames that show the window show it away from the place it stays at: "
        + "; ".join(wrong)
    )
    client.close()


def test_a_new_window_is_first_shown_where_it_stays_inside_the_work_area(start):
    session = start()
    shown_where_it_stays(session)
    session.log_report().assert_clean()


def test_a_new_window_larger_than_the_work_area_is_first_shown_fitted_to_it(start):
    session = start()
    # More cells than the work area has room for: at 1280 x 720 less the bar and the dock's room it is 584 px high.
    shown_where_it_stays(session, "-W", "150x44", "-o", "resize-by-cells=no")
    session.log_report().assert_clean()


# -- D6: minimise ----------------------------------------------------------------------------------------------------------------


def wait_dot(scene: Scene, narrow: bool) -> tuple[int, list[int]]:
    """Waits until the dock's dot strip is the narrow muted dot (`narrow`) or the focused window's accent pill, and returns it."""
    session = scene.session

    def ready():
        strip = dot_strip(session)
        if strip is None:
            return None
        columns, colour = strip
        if narrow:
            return strip if columns <= DOT_COLUMNS and saturation(colour) < 0.25 else None
        return strip if columns >= PILL_COLUMNS and saturation(colour) > 0.35 else None

    try:
        return session.wait_until(
            ready, 10, f"the dock's dot to be {'the narrow muted dot' if narrow else 'the accent pill'}"
        )
    except TimeoutError:
        session.screenshot(f"dot-not-{'narrow' if narrow else 'pill'}")
        raise TimeoutError(
            f"the dock's dot is {dot_strip(session)}, not {'the narrow muted dot' if narrow else 'the accent pill'}; "
            f"the compositor says minimised={scene.minimised()}"
        ) from None


def minimise_by(how: str, scene: Scene) -> None:
    if how == "tile":
        scene.click_tile()
    elif how == "button":
        scene.click_button(0)
    else:
        scene.session.key("Super_L", "h", settle=0.3)


@pytest.mark.parametrize("how", ["tile", "button", "key"])
def test_the_dock_shows_a_window_minimised_whoever_asked_and_shows_it_back_again(start, how):
    session = start()
    config = session.root / "home" / ".config" / "gnoblin" / "config.kdl"
    if how == "key":
        config.write_text(config.read_text() + "\n" + SHORTCUTS)
        session.gnoblinctl("config", "reload")
        time.sleep(0.8)
    scene = Scene(session, open_window(session))
    wait_dot(scene, narrow=False)
    session.screenshot("focused")
    minimise_by(how, scene)
    scene.wait(lambda: scene.minimised(), "the compositor to say the window is minimised")
    wait_dot(scene, narrow=True)
    session.screenshot("minimised")
    # The tile brings it back, however it was minimised: the dock reads the compositor's state, not its own last request.
    scene.click_tile()
    scene.wait(lambda: not scene.minimised(), "the compositor to say the window is back")
    wait_dot(scene, narrow=False)
    session.screenshot("restored")
    session.log_report().assert_clean()


# -- D5: maximise and restore ----------------------------------------------------------------------------------------------------


def extent(session: Session, shot, empty, rest: tuple[int, int, int, int]) -> float | None:
    """How far a window has grown from its place to the whole output: the mean of how far the left and right edges of its title bar
    have gone. The title bar is the frame plugin's, drawn at the window's size as the compositor holds it; the client's own picture
    lags behind the size it is asked for on a busy machine, and a frame of that is not a window that has shrunk."""
    found = box(shot, empty, BELOW_THE_BAR)
    if found is None:
        return None
    top = found[1]
    bar = box(shot, empty, (0, top, WIDTH, top + BAR - 3))
    if bar is None:
        return None
    left_room, right_room = rest[0], WIDTH - rest[2]
    grown_left, grown_right = rest[0] - bar[0], bar[2] - rest[2]
    return max(0.0, (grown_left / left_room + grown_right / right_room) / 2)


def content_extent(session: Session, shot, empty, rest: tuple[int, int, int, int]) -> float | None:
    """How far what the window shows has grown from its place to the whole output: the left and right edges of everything of the window
    on screen, the client's picture included. A frame that is drawn a turn after the window moved is part of this and not told apart
    from the window."""
    found = box(shot, empty, BELOW_THE_BAR)
    if found is None:
        return None
    left_room, right_room = rest[0], WIDTH - rest[2]
    grown_left, grown_right = rest[0] - found[0], found[2] - rest[2]
    return max(0.0, (grown_left / left_room + grown_right / right_room) / 2)


def describe(frames, asked: float, progress) -> str:
    return ", ".join(
        f"[{frame.begin - asked:+.3f}..{frame.end - asked:+.3f} #{frame.id}: "
        + ("-" if (value := progress(frame.shot)) is None else f"{value:.2f}")
        + "]"
        for frame in frames
    )


def assert_on_the_curve(
    frames, asked: float, progress, curve, seconds: float, label: str, *, rising: bool
) -> list[float]:
    """Holds every frame that shows the window to the curve over the frame's bracket, and returns the progress values of the frames that
    show it part of the way.

    `rising`: the progress goes from 0 to 1 (a maximise); otherwise from 1 to 0. The change starts some time after it was asked for
    (`LATENCY` at most): the curve is held to the frames for the one delay at which all of them fit, so the shape and the length are
    tested, not how quickly a loaded machine starts."""
    points = []
    for frame in frames:
        if frame.end < asked - SLACK:
            continue
        value = progress(frame.shot)
        if value is not None:
            points.append((frame, value))

    def violations(delay: float) -> list[str]:
        found = []
        for frame, value in points:
            low = curve((frame.begin - asked - delay - SLACK) / seconds)
            high = curve((frame.end - asked - delay + SLACK) / seconds)
            low, high = (low, high) if rising else (1.0 - high, 1.0 - low)
            if not low - TOLERANCE <= value <= high + TOLERANCE:
                found.append(
                    f"at {frame.end - asked:+.3f} s the progress is {value:.2f}, the curve has {low:.2f}..{high:.2f} there"
                )
        return found

    delays = [step / 100 for step in range(0, round(LATENCY * 100) + 1, 2)]
    best = min(delays, key=lambda delay: (len(violations(delay)), delay))
    found = violations(best)
    assert not found, (
        f"{label}: with the change starting {best:.2f} s late, {len(found)} frame(s) are off the curve: {'; '.join(found)}; "
        f"every frame: {describe(frames, asked, progress)}"
    )
    values = [value for _, value in points]
    turned = [
        f"{before:.2f} to {value:.2f}"
        for before, value in zip(values, values[1:], strict=False)
        if (value < before - 0.05 if rising else value > before + 0.05)
    ]
    assert not turned, f"{label}: the window turned back ({turned}): {describe(frames, asked, progress)}"
    return [value for value in values if 0.03 < value < 0.97]


def seen_in_time(label: str, attempt, reset) -> None:
    """Makes the motion (`attempt`, which holds it to everything and returns how many frames showed the window part of the way) until
    one frame did, undoing it with `reset` between attempts. A wrong motion fails on the first attempt: only "not seen enough" repeats."""
    counts: list[int] = []
    for _ in range(ATTEMPTS):
        counts.append(attempt())
        if counts[-1] >= 1:
            return
        reset()
    pytest.fail(
        f"{label}: in {ATTEMPTS} attempts the most frames that showed the window part of the way was {max(counts)} ({counts})"
    )


def test_the_maximise_and_restore_buttons_grow_and_shrink_the_window_over_250_ms_on_ease_out_quad(start):
    session = start()
    empty = session.settled()
    place(session, 300, 200, 500, 320)
    client = open_window(session, "-W", "50x14", "-o", "resize-by-cells=no")
    scene = Scene(session, client)
    rest = box(session.capture(), empty, BELOW_THE_BAR)
    assert rest is not None, "the window is not on the screen"

    def progress(shot):
        return extent(session, shot, empty, rest)

    def toggle() -> None:
        wanted = not scene.maximised()
        scene.click_button(1)
        session.wait_until(lambda: scene.maximised() == wanted, 10, "the window to change")
        time.sleep(0.7)

    def maximise() -> int:
        frames, asked = sampled(session, lambda: scene.click_button(1), 1.0)
        keep(session, "maximise", frames, asked)
        session.wait_until(lambda: scene.maximised(), 10, "the window to be maximised")
        middle = assert_on_the_curve(frames, asked, progress, quad, MAXIMISE_S, "maximise", rising=True)
        time.sleep(0.7)
        end = progress(session.capture())
        assert end is not None and end > 0.97, f"the window did not end maximised: {end}"
        return len(middle)

    def unmaximise() -> int:
        frames, asked = sampled(session, lambda: scene.click_button(1), 1.0)
        keep(session, "unmaximise", frames, asked)
        session.wait_until(lambda: not scene.maximised(), 10, "the window to be restored")
        middle = assert_on_the_curve(frames, asked, progress, quad, MAXIMISE_S, "restore", rising=False)
        time.sleep(0.7)
        end = progress(session.capture())
        assert end is not None and abs(end) < 0.03, f"the window did not end at its place: {end}"
        return len(middle)

    seen_in_time("maximise", maximise, toggle)
    # And back: each attempt starts from a maximised window.
    seen_in_time("restore", unmaximise, toggle)
    # The maximised window fills the work area: the output less the bar and the dock's room.
    toggle()
    shot = session.capture()
    window = window_of(session, client)
    assert window["x"] == 0 and window["width"] == WIDTH, f"the maximised window is {window}"
    assert window["y"] >= TOP_BAR + BAR and window["y"] + window["height"] <= HEIGHT - DOCK_ROOM + 1, (
        f"the maximised window is not in the work area: {window}"
    )
    session.screenshot("maximised")
    assert shot is not None
    session.log_report().assert_clean()


def test_with_reduced_motion_a_maximise_is_instant(start):
    session = start(reduced=True)
    empty = session.settled()
    place(session, 300, 200, 500, 320)
    client = open_window(session, "-W", "50x14", "-o", "resize-by-cells=no")
    scene = Scene(session, client)
    rest = box(session.capture(), empty, BELOW_THE_BAR)
    assert rest is not None
    frames, asked = sampled(session, lambda: scene.click_button(1), 1.0)
    keep(session, "reduced-motion", frames, asked)
    for frame in frames:
        value = content_extent(session, frame.shot, empty, rest)
        assert value is None or value < 0.03 or value > 0.97, (
            f"a part-way window at {frame.end - asked:+.3f} s: {value:.2f}; "
            + describe(frames, asked, lambda shot: content_extent(session, shot, empty, rest))
        )
    session.wait_until(lambda: scene.maximised(), 10, "the window to be maximised")
    session.log_report().assert_clean()
