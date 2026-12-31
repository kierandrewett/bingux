"""How a window opens, closes, minimises into the dock and comes back, in a real Gnoblin session of the shell's plugins
(`design/surfaces/window-motion.md`).

Each test starts its own headless Gnoblin with what the installed session runs around a window: the wallpaper (a solid picture, so
a window is what is not that colour), the title bars of `bingux-window-frames`, the `window-motion` plugin and the `window-state`
block of `gnoblin/bingux.kdl`; the tests of minimise and restore add the top bar, the dock and `window-tools`. One pinned app,
`alpha`, is a foot terminal; its window is the one a test moves.

What is read, and how:

* Every frame the compositor presents (`session.frame_recorder()`, `bxdesktop/frames.py`) with the bracket of when it was on the screen.
  A screenshot takes half a second on a loaded machine and misses a motion of a few hundred milliseconds; a recorded frame is exact
  about when it was presented, and a frame the recorder was too slow to ask for is missing but never wrong.
* A window's pose in a frame (`bxdesktop/window_motion.py`): how much of itself it shows in the middle of its place (its opacity, since a
  terminal is one colour there) and the box it fills (its scale). Each is held to the curve over the whole bracket of the frame, from
  the time the plugin says it wrote the motion (`window-motion::history`, on the clock of the recorder) plus one delay that fits all
  the frames: the compositor plays a timed write from its next turn, which on a loaded machine is a few frames late.
* An interruption: the window is closed, restored or minimised at about 30, 50 and 70 % of the motion in play. Where the interruption
  landed is read from the plugin's own times, not from the sleep that asked for it, and each test says it. The frames must follow the
  curve that goes on from the pose on screen at that time (no jump, no start again), no frame may show a pose past the one the
  interruption met, and the window ends where the last request put it.

A recorded frame is one every 50 to 100 ms on a machine this loaded, so a motion of 100 ms may show one part-way frame or none; the
tests make the motion again (`ATTEMPTS`) until enough frames showed it part of the way. A wrong motion fails on the first attempt.
"""

from __future__ import annotations

import json
import stat
import subprocess
import time
from pathlib import Path

import pytest
from bxdesktop import Session, backdrop
from bxdesktop.kdl import Block, SessionConfig, native_plugin, shipped_plugin
from bxdesktop.window_motion import (
    Measured,
    Reader,
    Track,
    box,
    build_poke,
    describe,
    ease_out_expo,
    ease_out_quad,
    fit,
    history,
    started_at,
)

pytestmark = pytest.mark.needs_gnoblin

APP = "alpha"
WIDTH, HEIGHT = 1280, 720
TOP_BAR = 32
BAR = 33
# Where the window rests: its content's top left corner and size.
AT, SIZE = (100, 200), (500, 320)
ATTEMPTS = 16
# The part-way frames a motion has to show in all, over all its attempts.
ENOUGH = 2

OPEN_MS, CLOSE_MS, DIALOG_MS, MINIMISE_MS = 0.280, 0.180, 0.100, 0.400
# What a scale read from the box of a window may be out by, as a share of its size: an edge is found to a pixel or two.
SCALE_TOLERANCE = 0.035
OPACITY_TOLERANCE = 0.14
CONTROL = "/tmp/bx-control"
CLIENT = Path(__file__).resolve().parents[1] / "clients" / "gtk_window.py"

SHORTCUTS = (
    "shortcuts {\n"
    '    minimise binding="Super+h" call="window-state::minimise"\n'
    '    close binding="Super+q" call="window-state::close"\n'
    "}\n"
)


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


# -- the curves ------------------------------------------------------------------------------------------------------------------


def open_opacity(t: float) -> float:
    """The fade of an open is done by 0.45 of its time."""
    return ease_out_expo(t / (OPEN_MS * 0.45))


def open_scale(t: float) -> float:
    return 0.9 + 0.1 * ease_out_expo(t / OPEN_MS)


def close_from(opacity: float, scale: float, at: float):
    """The two curves of a close that starts at time `at` from `opacity` and `scale`."""

    def faded(t: float) -> float:
        return opacity * (1.0 - ease_out_quad((t - at) / CLOSE_MS))

    def shrunk(t: float) -> float:
        return scale + (0.94 - scale) * ease_out_quad((t - at) / CLOSE_MS)

    return faded, shrunk


OPEN = {
    "opacity": Track(open_opacity, OPACITY_TOLERANCE),
    "width": Track(open_scale, SCALE_TOLERANCE),
}
CLOSE = {
    "opacity": Track(lambda t: 1.0 - ease_out_quad(t / CLOSE_MS), OPACITY_TOLERANCE),
    "width": Track(lambda t: 1.0 - 0.06 * ease_out_quad(t / CLOSE_MS), SCALE_TOLERANCE),
}


def interrupted(first_at: float) -> dict[str, Track]:
    """An open that a close met `first_at` seconds in: the open's curves until then, and the close from the pose they had reached."""
    faded, shrunk = close_from(open_opacity(first_at), open_scale(first_at), first_at)
    return {
        "opacity": Track(lambda t: open_opacity(t) if t < first_at else faded(t), OPACITY_TOLERANCE),
        "width": Track(lambda t: open_scale(t) if t < first_at else shrunk(t), SCALE_TOLERANCE),
    }


# -- the session -----------------------------------------------------------------------------------------------------------------


@pytest.fixture
def libraries(plugin_stack):
    found = {
        name: plugin_stack.shell_plugin(f"bingux-shell-{name}")
        for name in ("top-bar", "dock", "window-tools", "window-frames", "window-motion")
    }
    missing = [name for name, path in found.items() if path is None]
    if missing:
        pytest.skip(f"not built: {', '.join(missing)} (`cargo build --manifest-path shell/Cargo.toml`)")
    return found


@pytest.fixture
def start(request, plugin_stack, artifact_root, libraries):
    """A function that starts the desktop; every session it made is stopped afterwards."""
    sessions: list[Session] = []

    def start(*, dock: bool = False, reduced: bool = False, extra: str = "") -> Session:
        state = shipped_plugin("window-state", Path("/unused/window-state.so"))
        plugins = [
            Block("safe-areas", switch=True),
            backdrop.plugin(plugin_stack),
            shipped_plugin("bingux-window-frames", libraries["window-frames"]),
            shipped_plugin("window-motion", libraries["window-motion"]),
            Block("window-state", tuple(setting for setting in state.settings if setting[0] != "path")),
        ]
        if dock:
            plugins[2:2] = [
                native_plugin("top-bar", libraries["top-bar"]),
                native_plugin("dock", libraries["dock"]),
                native_plugin("window-tools", libraries["window-tools"]),
            ]
        blocks = (Block("appearance", (("reduced-motion", True),)),) if reduced else ()
        config = SessionConfig(renderer=request.config.getoption("--renderer"), plugins=tuple(plugins), blocks=blocks)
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
        names = ["bingux-window-frames", "window-motion", "wallpaper"]
        if dock:
            names += ["top-bar", "dock", "window-tools"]
        for name in names:
            session.wait_until(
                lambda name=name: plugin_state(session, name) == "running", 30, f"the {name} plugin to run"
            )
        backdrop.show(session)
        if dock:
            session.wait_until(
                lambda: not session.capture().is_blank((0, 0, WIDTH, TOP_BAR)), 30, "the bar to be drawn"
            )
        config_path = session.root / "home" / ".config" / "gnoblin" / "config.kdl"
        config_path.write_text(config_path.read_text() + "\n" + SHORTCUTS + extra)
        session.gnoblinctl("config", "reload")
        time.sleep(0.8)
        session.run(["mkdir", "-p", CONTROL])
        return session

    yield start
    for session in sessions:
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


def plugin_state(session: Session, name: str) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == name), {}).get("state")


def place(session: Session, x: int, y: int, width: int, height: int, app: str = APP, framed: bool = True) -> None:
    """A rule that opens the app floating with its content at (x, y). A framed window has its title bar above (x, y)."""
    config = session.root / "home" / ".config" / "gnoblin" / "config.kdl"
    text = config.read_text()
    top = y - BAR if framed else y
    rule = (
        f'    rule "place-{app}" {{\n        match app-id="{app}"\n        position {x} {top}\n'
        f"        size {width} {height}\n    }}\n"
    )
    if "window-rules {\n" in text:
        text = text.replace("window-rules {\n", "window-rules {\n" + rule, 1)
    else:
        text += "\nwindow-rules {\n" + rule + "}\n"
    config.write_text(text)
    session.gnoblinctl("config", "reload")
    time.sleep(0.8)


def terminal_argv() -> list[str]:
    # Its first picture is the size the window rests at: a window that is made smaller or larger after it maps is not a motion to read.
    return ["foot", "-T", APP, "-a", APP, "-w", f"{SIZE[0]}x{SIZE[1]}", "sleep", "600"]


def log_offset(session: Session) -> int:
    path = session.log_path("gnoblin.log")
    return path.stat().st_size if path.exists() else 0


def wait_for_log(session: Session, offset: int, text: str, timeout: float = 60.0) -> float:
    """Waits for `text` in the compositor's log past `offset`, polling the file itself so that the time it returns at is close to
    when the line was written (a `gnoblinctl` call takes tens of milliseconds). Returns `time.monotonic()` at that moment."""
    path = session.log_path("gnoblin.log")
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if path.exists() and text in path.read_bytes()[offset:].decode(errors="replace"):
            return time.monotonic()
        time.sleep(0.004)
    raise TimeoutError(f"{text!r} did not appear in the log")


def motion_entries(session: Session, kind: str, window: int | None = None) -> list[dict]:
    return [e for e in history(session) if e["kind"] == kind and (window is None or e["window"] == window)]


def tap_chord(session: Session, modifier: str, key: str) -> float:
    """A chord on the session's virtual keyboard, which takes a millisecond or two (a `wtype` process takes a tenth of a second or
    more on a loaded machine, and a motion read to a few frames must know when it was asked). Returns `time.monotonic()` at the key."""
    session.key_down(modifier, settle=0.0)
    session.key_tap(key, settle=0.0)
    asked = time.monotonic()
    session.key_up(modifier, settle=0.0)
    return asked


def close_by_key(session: Session) -> float:
    """Asks the window that has the keyboard to close, as a person does (`window-state::close` on a key): the program answers by
    destroying its window, which is what the close motion plays on. A program that is ended by a signal drops its connection and
    its window is gone at once. Returns `time.monotonic()` at the key."""
    return tap_chord(session, "Super_L", "q")


def window_gone(session: Session, window: int) -> bool:
    return all(w["id"] != window for w in session.windows())


class Rest:
    """What the desktop looks like without the window, and with it at rest, and how to read a window's pose from a frame."""

    def __init__(self, session: Session, region=(0, TOP_BAR, WIDTH, HEIGHT)):
        self.session, self.region = session, region
        self.empty = session.settled()

    def reader(self, shot, inner_fraction: float = 0.5, bar: int = BAR - 3) -> Reader:
        found = box(shot, self.empty, self.region)
        assert found is not None, "the window is not on the screen"
        left, top, right, bottom = found
        width, height = right - left, bottom - top
        cut_x, cut_y = int(width * (1 - inner_fraction) / 2), int(height * (1 - inner_fraction) / 2)
        inner = (left + cut_x, top + cut_y, right - cut_x, bottom - cut_y)
        return Reader(self.empty, shot, self.region, found, inner, bar=bar)


def measurements(
    frames, reader: Reader, since: float, *, gone_is_zero: bool = False, heights: bool = False
) -> list[Measured]:
    """The opacity and width of the window in each frame presented after `since`, and its height when `heights` (a dialog's scale is
    along its height; for the others the client's picture lags behind the size the window has)."""
    found = []
    for frame in frames:
        if frame.end < since - 0.02:
            continue
        pose = reader.pose(frame.shot)
        if pose is None:
            if gone_is_zero:
                found.append(Measured(frame.begin, frame.end, frame.id, "opacity", 0.0))
            continue
        found.append(Measured(frame.begin, frame.end, frame.id, "opacity", pose.opacity))
        if pose.width is not None:
            found.append(Measured(frame.begin, frame.end, frame.id, "width", pose.width))
        if heights and pose.height is not None:
            found.append(Measured(frame.begin, frame.end, frame.id, "height", pose.height))
    return found


def part_way(measured: list[Measured]) -> int:
    """How many frames show the window neither gone nor whole."""
    return len({m.frame_id for m in measured if m.name == "opacity" and 0.05 < m.value < 0.95})


def keep(session: Session, name: str, frames) -> None:
    from PIL import Image

    folder = session.artefacts / "frames"
    folder.mkdir(parents=True, exist_ok=True)
    for frame in frames:
        Image.fromarray(frame.shot.pixels).save(folder / f"{name}-{frame.id}.png", compress_level=1)


def assert_fits(label: str, measured: list[Measured], tracks, anchor: float) -> float:
    delay, found = fit(measured, tracks, anchor)
    assert not found, (
        f"{label}: with the motion starting {delay:.2f} s after the plugin wrote it, {len(found)} value(s) are off the curve: "
        f"{'; '.join(found)}; every value: {describe(measured, anchor)}"
    )
    return delay


# -- open and close --------------------------------------------------------------------------------------------------------------


def test_a_window_opens_over_280_ms_on_ease_out_expo_with_the_fade_done_at_45_percent(start):
    session = start()
    place(session, *AT, *SIZE)
    rest = Rest(session)
    part = 0
    for attempt in range(ATTEMPTS):
        recorder = session.frame_recorder()
        recorder.start()
        try:
            time.sleep(0.25)
            offset = log_offset(session)
            asked = time.monotonic()
            client = session.spawn(terminal_argv(), name=f"open-{attempt}")
            wait_for_log(session, offset, "over 280", 90)
            time.sleep(1.5)
        finally:
            frames = recorder.stop()
        shot = session.capture()
        reader = rest.reader(shot)
        entry = motion_entries(session, "open")[-1]
        measured = measurements(frames, reader, asked)
        keep(session, f"open-{attempt}", frames)
        assert_fits(f"open (attempt {attempt})", measured, OPEN, started_at(entry))
        # The window ends at rest: whole, at its size.
        final = reader.pose(shot)
        assert final is not None and final.opacity > 0.97 and abs((final.width or 0) - 1) < 0.02, f"it ends as {final}"
        part += part_way(measured)
        client.end()
        session.wait_until(lambda w=entry["window"]: window_gone(session, w) or None, 20, "the window to go")
        time.sleep(0.6)
        if part >= ENOUGH:
            break
    assert part >= ENOUGH, f"only {part} recorded frames showed a window part of the way in, in {ATTEMPTS} attempts"
    session.log_report().assert_clean()


class Windows:
    """The program of `clients/gtk_window.py windows`: a small window that stays and ordinary windows that open on a touch of a file and
    close on a close request, with the program still running. A window its program destroys while the program stays is what the
    compositor can keep for a close motion; `test_a_program_that_quits_with_its_window_gets_the_close_motion` is the other kind."""

    def __init__(self, session: Session):
        self.session = session
        self.client = session.spawn(
            ["python3", str(CLIENT), "windows"],
            env={"GTK_A11Y": "none", "NO_AT_BRIDGE": "1", "BX_CLIENT_CONTROL": CONTROL},
            name="windows",
        )
        session.wait_until(
            lambda: any(w.get("title") == "windows" for w in session.windows()) or None, 90, "the program's window"
        )
        time.sleep(2.0)

    def open(self) -> tuple[int, float]:
        """Opens an ordinary window; returns its id and when its open motion began (`time.monotonic()`, close to the plugin's write)."""
        known = {e["window"] for e in motion_entries(self.session, "open")}
        offset = log_offset(self.session)
        self.session.run(["touch", f"{CONTROL}/open-window"])
        began = wait_for_log(self.session, offset, "over 280", 90)
        window = next(e["window"] for e in motion_entries(self.session, "open") if e["window"] not in known)
        return window, began

    def wait_gone(self, window: int) -> None:
        self.session.wait_until(lambda: window_gone(self.session, window) or None, 20, "the window to go")


def test_a_window_closes_over_180_ms_on_ease_out_quad_and_is_gone_after_it(start):
    session = start()
    windows = Windows(session)
    rest = Rest(session)
    reader = None
    part = 0
    for attempt in range(ATTEMPTS):
        window, _ = windows.open()
        time.sleep(1.5)
        if reader is None:
            reader = rest.reader(session.capture())
        recorder = session.frame_recorder()
        recorder.start()
        try:
            time.sleep(0.25)
            asked = close_by_key(session)
            windows.wait_gone(window)
            time.sleep(0.5)
        finally:
            frames = recorder.stop()
        entry = motion_entries(session, "close", window)[-1]
        measured = measurements(frames, reader, asked, gone_is_zero=True)
        keep(session, f"close-{attempt}", frames)
        assert_fits(f"close (attempt {attempt})", measured, CLOSE, started_at(entry))
        # Only the window that stays is on the screen.
        assert reader.pose(session.capture()) is None, "the window is still on the screen"
        part += part_way(measured)
        if part >= ENOUGH:
            break
    assert part >= ENOUGH, f"only {part} recorded frames showed a window part of the way out, in {ATTEMPTS} attempts"
    session.log_report().assert_clean()


def test_a_program_that_quits_with_its_window_gets_the_close_motion(start):
    """A terminal ends with its window: the window must still go on the close motion, not vanish."""
    session = start()
    place(session, *AT, *SIZE)
    client = session.spawn(terminal_argv(), name="quits")
    session.wait_until(lambda: motion_entries(session, "open") or None, 90, "the window to open")
    window = motion_entries(session, "open")[-1]["window"]
    time.sleep(1.5)
    close_by_key(session)
    session.wait_until(lambda: window_gone(session, window) or None, 20, "the window to go")
    assert motion_entries(session, "close", window), "the window went with no close motion"
    client.end()


def poke_argv(session: Session, close_after_ms: int) -> list[str]:
    """`tests/lib/window-poke.c`: a plain window that destroys itself `close_after_ms` after its first frame and keeps its connection
    for 1.5 s, so that the window goes while its client stays."""
    program = build_poke(session.root / "tmp")
    return [f"/tmp/{program.name}", str(SIZE[0]), str(SIZE[1]), str(close_after_ms), "1500"]


@pytest.mark.parametrize("share", [0.3, 0.5, 0.7])
def test_a_close_that_meets_an_open_goes_on_from_the_pose_on_screen(start, share):
    """A window closed at about `share` of its open goes on from the scale and opacity it has: the curve of the close, started there.

    The client closes its window a set time after its first frame; where that landed in the open is read from the plugin's own times,
    and the next try is moved by how far it was off."""
    session = start()
    place(session, *AT, *SIZE, app="bx-poke", framed=False)
    rest = Rest(session)
    first = session.spawn(poke_argv(session, 4000), name="poke-rest")
    session.wait_until(lambda: motion_entries(session, "open") or None, 90, "the window to open")
    time.sleep(1.5)
    reader = rest.reader(session.capture(), bar=0)
    first.end()
    session.wait_until(
        lambda: all(window_gone(session, e["window"]) for e in motion_entries(session, "open")) or None, 20, "it to go"
    )
    time.sleep(0.8)
    after_ms = share * OPEN_MS * 1000
    landed: list[float] = []
    for attempt in range(ATTEMPTS):
        recorder = session.frame_recorder()
        recorder.start()
        try:
            time.sleep(0.25)
            known = {e["window"] for e in motion_entries(session, "open")}
            offset = log_offset(session)
            asked = time.monotonic()
            client = session.spawn(poke_argv(session, round(after_ms)), name=f"poke-{attempt}")
            wait_for_log(session, offset, "close over 180", 90)
            time.sleep(0.8)
        finally:
            frames = recorder.stop()
        client.end()
        window = next(e["window"] for e in motion_entries(session, "open") if e["window"] not in known)
        opened = motion_entries(session, "open", window)[-1]
        closed = motion_entries(session, "close", window)
        keep(session, f"cut-{share}-{attempt}", frames)
        at = started_at(closed[-1]) - started_at(opened)
        landed.append(at / OPEN_MS)
        after_ms += (share - at / OPEN_MS) * OPEN_MS * 1000
        after_ms = max(0.0, after_ms)
        if not 0.1 < at / OPEN_MS < 0.95:
            continue
        measured = measurements(frames, reader, asked, gone_is_zero=True)
        assert_fits(f"close at {at / OPEN_MS:.0%} of the open", measured, interrupted(at), started_at(opened))
        # No frame shows the window further on than the pose the close met: it does not go on opening after the close.
        met = open_opacity(at)
        later = [
            m
            for m in measured
            if m.name == "opacity" and m.begin > started_at(closed[-1]) + 0.4 and m.value > met + OPACITY_TOLERANCE
        ]
        assert not later, (
            f"frames show the window more opaque than {met:.2f} after the close: {describe(later, started_at(opened))}"
        )
        if abs(at / OPEN_MS - share) < 0.22:
            return
    pytest.fail(f"the close never met the open near {share:.0%}; it landed at {[f'{value:.0%}' for value in landed]}")


# -- dialogs ---------------------------------------------------------------------------------------------------------------------


@pytest.fixture
def gtk_clients() -> None:
    probe = "import gi; gi.require_version('Gtk', '4.0'); gi.require_version('Adw', '1'); from gi.repository import Adw, Gtk"
    done = subprocess.run(["python3", "-c", probe], capture_output=True, text=True, check=False)
    if done.returncode != 0:
        pytest.skip(f"no PyGObject with GTK 4 and libadwaita: {done.stderr.strip().splitlines()[-1:]}")


def test_a_dialog_opens_and_closes_along_its_height_in_100_ms(start, gtk_clients):
    session = start()
    empty = session.settled()
    parent = session.launch(
        ["python3", str(CLIENT), "parent"],
        env={
            "GTK_A11Y": "none",
            "NO_AT_BRIDGE": "1",
            "BX_CLIENT_CONTROL": CONTROL,
            "BX_CLIENT_DIALOG": "modeless",
            "BX_CLIENT_DIALOG_DARK": "1",
        },
        name="parent",
        timeout=90,
    )
    session.wait_until(
        lambda: box(session.capture(), empty, (0, TOP_BAR, WIDTH, HEIGHT)) is not None or None,
        60,
        "the parent to be drawn",
    )
    time.sleep(2.0)
    apart = session.settled()

    def control(name: str) -> None:
        session.run(["touch", f"{CONTROL}/{name}"])

    def dialog_windows() -> list[dict]:
        return [e for e in history(session) if e["kind"].startswith("dialog")]

    # The dialog at rest, once, to know where it is and what it shows.
    control("open")
    session.wait_until(lambda: dialog_windows() or None, 60, "the dialog to open")
    time.sleep(1.5)
    with_dialog = session.capture()
    region = (0, TOP_BAR, WIDTH, HEIGHT)
    found = box(with_dialog, apart, region)
    assert found is not None, "the dialog is not on the screen"
    left, top, right, bottom = found
    cut_x, cut_y = (right - left) // 4, (bottom - top) // 4
    reader = Reader(apart, with_dialog, region, found, (left + cut_x, top + cut_y, right - cut_x, bottom - cut_y))
    control("close")
    session.wait_until(
        lambda: any(e["kind"] == "dialog-close" for e in history(session)) or None, 30, "the dialog to close"
    )
    time.sleep(1.0)

    opening = {
        "opacity": Track(lambda t: ease_out_quad(t / DIALOG_MS), OPACITY_TOLERANCE),
        "height": Track(lambda t: 0.01 + 0.99 * ease_out_quad(t / DIALOG_MS), 0.1),
    }
    closing = {
        "opacity": Track(lambda t: 1.0, OPACITY_TOLERANCE),
        "height": Track(lambda t: 1.0 - 0.99 * ease_out_quad(t / DIALOG_MS), 0.1),
    }
    seen_open = seen_close = 0
    for attempt in range(ATTEMPTS * 2):
        recorder = session.frame_recorder()
        recorder.start()
        try:
            time.sleep(0.25)
            before = len(history(session))
            asked = time.monotonic()
            control("open")
            session.wait_until(lambda b=before: len(history(session)) > b or None, 30, "the dialog to open")
            time.sleep(1.5)
            opened_frames = recorder.stop()
            recorder.start()
            time.sleep(0.25)
            asked_close = time.monotonic()
            control("close")
            session.wait_until(
                lambda b=before: any(e["kind"] == "dialog-close" for e in history(session)[b:]) or None,
                30,
                "the dialog to close",
            )
            time.sleep(1.0)
        finally:
            closed_frames = recorder.stop()
        entries = history(session)[before:]
        opened = next(e for e in entries if e["kind"] == "dialog-open")
        closed = next(e for e in entries if e["kind"] == "dialog-close")
        keep(session, f"dialog-open-{attempt}", opened_frames)
        keep(session, f"dialog-close-{attempt}", closed_frames)
        measured_open = [m for m in measurements(opened_frames, reader, asked, heights=True) if m.name != "width"]
        measured_close = [
            m
            for m in measurements(closed_frames, reader, asked_close, gone_is_zero=True, heights=True)
            if m.name != "width"
        ]
        # Only the opacity of a dialog's open is a fade; the close moves its height alone, and the dialog is gone after it.
        assert_fits("dialog open", measured_open, opening, started_at(opened))
        assert_fits("dialog close", [m for m in measured_close if m.name == "height"], closing, started_at(closed))
        seen_open += len({m.frame_id for m in measured_open if m.name == "height" and 0.08 < m.value < 0.92})
        seen_close += len({m.frame_id for m in measured_close if m.name == "height" and 0.08 < m.value < 0.92})
        if seen_open >= 1 and seen_close >= 1:
            break
    assert seen_open >= 1 and seen_close >= 1, f"part-way frames: open {seen_open}, close {seen_close}"
    assert session.windows(), "the parent is gone"
    parent.end()
    session.log_report().assert_clean()


# -- reduced motion --------------------------------------------------------------------------------------------------------------


def test_with_reduced_motion_a_window_opens_and_goes_at_once(start):
    session = start(reduced=True)
    place(session, *AT, *SIZE)
    rest = Rest(session)
    recorder = session.frame_recorder()
    recorder.start()
    try:
        time.sleep(0.25)
        client = session.spawn(terminal_argv(), name="reduced")
        session.wait_until(
            lambda: any(w.get("title") == APP for w in session.windows()) or None, 60, "the window to open"
        )
        time.sleep(1.5)
        opened = recorder.stop()
        reader = rest.reader(session.capture())
        recorder.start()
        time.sleep(0.25)
        client.end()
        session.wait_until(
            lambda: not any(w.get("title") == APP for w in session.windows()) or None, 20, "the window to go"
        )
        time.sleep(0.6)
    finally:
        closed = recorder.stop()
    for name, frames in (("open", opened), ("close", closed)):
        for frame in frames:
            pose = reader.pose(frame.shot)
            assert pose is None or pose.opacity < 0.05 or (pose.opacity > 0.95 and abs((pose.width or 1) - 1) < 0.03), (
                f"a part-way window in the {name}: {pose}"
            )
    assert not [e for e in history(session) if e["kind"] in ("open", "close")], "a motion was played"
    session.log_report().assert_clean()


# -- minimise and restore to the dock -------------------------------------------------------------------------------------------


def tile_point() -> tuple[int, int]:
    """The middle of the one pinned tile: the dock is centred at the bottom of the output and its row is one tile (72 px) wide."""
    return WIDTH // 2, HEIGHT - 8 - 44


class Dock:
    """A window to be minimised into the dock, and the means to ask for it."""

    def __init__(self, session: Session):
        self.session = session
        place(session, *AT, *SIZE)
        # The region stops above the tile's tooltip, which the pointer parked on the tile brings up: a window that has gone into the
        # dock is read to the point where it has gone below this line.
        self.rest = Rest(session, region=(0, TOP_BAR, WIDTH, HEIGHT - 130))
        self.client = session.spawn(terminal_argv(), name="docked")
        session.wait_until(lambda: motion_entries(session, "open") or None, 90, "the window to open")
        self.window = motion_entries(session, "open")[-1]["window"]
        time.sleep(1.5)
        self.shot = session.capture()
        self.reader = self.rest.reader(self.shot)

    def minimised(self) -> bool:
        """What the compositor says through the title bar plugin, which reads the window's own `minimised`."""
        answer = self.session.gnoblinctl("--json", "plugin", "call", "window-frames::status").strip()
        value = json.loads(answer)
        if isinstance(value, dict):
            value = next((inner for inner in value.values() if isinstance(inner, str)), answer)
        status = json.loads(value) if isinstance(value, str) else value
        frame = next((f for f in status["frames"] if f["app_id"] == APP), None)
        return bool(frame and frame.get("minimised"))

    def minimise(self) -> float:
        return tap_chord(self.session, "Super_L", "h")

    def click_tile(self, away: bool = True) -> float:
        """A click on the tile, with the pointer going there and away in the same breath: it stays no time for the tile's tip.
        `away` False leaves the pointer on the tile, for a caller that is timing a second request and moves it later."""
        self.session.move(*tile_point(), settle=0.0)
        self.session._pointer.send("press left")
        self.session._pointer.send("release left")
        asked = time.monotonic()
        if away:
            self.session.move(10, HEIGHT // 2, settle=0.0)
        return asked

    def progress(self, shot) -> float | None:
        """How far the window has gone toward the tile: the way its middle has gone from where it rests, across, as a share of the way
        there (the tile is in the middle of the output, the window to its left)."""
        pose = self.reader.pose(shot, still_inside=False)
        if pose is None or pose.middle_x is None:
            return None
        rest_middle = (self.reader.rest[0] + self.reader.rest[2]) / 2
        gone = pose.middle_x * self.reader.rest_width
        return gone / (tile_point()[0] - rest_middle)

    def settle(self, minimised: bool) -> None:
        self.session.wait_until(lambda: True if self.minimised() == minimised else None, 20, "the window to settle")
        time.sleep(0.8)


def turns_once(values: list[float], *, rising_first: bool, slack: float = 0.1) -> bool:
    """Whether `values` go one way and then the other, once: up and then down (`rising_first`) or down and then up. A step against
    the way of the moment smaller than `slack` is a reading that is a little off, not a turn."""
    first_way = 1 if rising_first else -1
    phase = 0
    for before, value in zip(values, values[1:], strict=False):
        step = (value - before) * first_way
        if phase == 0 and step < -slack:
            phase = 1
        elif phase == 1 and step > slack:
            return False
    return True


def progress_points(dock: Dock, frames, since: float) -> list[Measured]:
    found = []
    for frame in frames:
        if frame.end < since - 0.02:
            continue
        value = dock.progress(frame.shot)
        # A window too small or too faint to find is far along; it is not a value to hold to the curve.
        if value is not None:
            found.append(Measured(frame.begin, frame.end, frame.id, "progress", value))
    return found


@pytest.mark.parametrize("way", ["minimise", "restore"])
def test_minimise_and_restore_go_to_and_from_the_dock_over_400_ms_on_ease_out_expo(start, way):
    session = start(dock=True)
    dock = Dock(session)
    seen = 0
    for attempt in range(ATTEMPTS):
        if way == "restore" and not dock.minimised():
            dock.minimise()
            dock.settle(True)
        recorder = session.frame_recorder()
        recorder.start()
        try:
            time.sleep(0.25)
            asked = dock.minimise() if way == "minimise" else dock.click_tile()
            dock.settle(way == "minimise")
        finally:
            frames = recorder.stop()
        keep(session, f"{way}-{attempt}", frames)
        measured = progress_points(dock, frames, asked)
        if way == "restore":
            measured = [Measured(m.begin, m.end, m.frame_id, m.name, 1.0 - m.value) for m in measured]
        tracks = {"progress": Track(lambda t: ease_out_expo(t / MINIMISE_MS), 0.1)}
        # The window goes from the dock to nothing at the end: a frame that shows none of it is a window that has arrived (1.0).
        assert_fits(way, measured, tracks, asked)
        seen += len({m.frame_id for m in measured if 0.08 < m.value < 0.92})
        if seen >= ENOUGH:
            break
        if way == "minimise":
            dock.click_tile()
            dock.settle(False)
    assert seen >= ENOUGH, f"only {seen} recorded frames showed the {way} part of the way, in {ATTEMPTS} attempts"
    session.log_report().assert_clean()


@pytest.mark.parametrize("share", [0.3, 0.5, 0.7])
@pytest.mark.parametrize("first", ["minimise", "restore"])
def test_a_minimise_and_a_restore_turn_each_other_round_from_where_the_window_is(start, first, share):
    """The opposite request at about `share` of the motion: the window goes on from the place it is at, back to where it came from, and
    never shows a place farther along than the one the request met."""
    session = start(dock=True)
    dock = Dock(session)
    landed: list[float] = []
    wait = share * MINIMISE_MS - 0.03
    for attempt in range(ATTEMPTS):
        if first == "restore" and not dock.minimised():
            dock.minimise()
            dock.settle(True)
        if first == "minimise" and dock.minimised():
            dock.click_tile()
            dock.settle(False)
        recorder = session.frame_recorder()
        recorder.start()
        try:
            time.sleep(0.25)
            began = dock.minimise() if first == "minimise" else dock.click_tile(away=False)
            time.sleep(max(0.0, wait))
            turned = dock.click_tile(away=False) if first == "minimise" else dock.minimise()
            session.move(10, HEIGHT // 2, settle=0.0)
            time.sleep(1.2)
        finally:
            frames = recorder.stop()
        keep(session, f"{first}-turned-{share}-{attempt}", frames)
        at = (turned - began) / MINIMISE_MS
        landed.append(at)
        # The click and the key take what they take on this machine: the next try is moved by how far this one was off.
        wait = max(0.0, wait + (share - at) * MINIMISE_MS)
        if not 0.1 < at < 0.95:
            continue
        points = progress_points(dock, frames, began)
        # `progress` is how far toward the tile, 0 at rest. A minimise that is turned round goes out and comes back, a restore that is
        # turned round comes in and goes back: the progress has one turning point and no second one, and it does not start again
        # from where it came (a jump would be a turn within a turn). A window too small or too faint to find is left out, so the frames
        # around the extreme may be missing.
        values = [m.value for m in points]
        assert turns_once(values, rising_first=first == "minimise"), (
            f"the {first} was not turned round once, steadily: {values}"
        )
        if first == "minimise":
            tail = [m.value for m in points if m.end > turned + 0.6]
            assert all(value < 0.1 for value in tail), f"the window did not come back to rest: {tail}"
        assert dock.minimised() == (first == "restore"), "the window ended in the wrong state"
        end = session.capture()
        if first == "minimise":
            rest_progress = dock.progress(end)
            assert rest_progress is not None and abs(rest_progress) < 0.05, (
                f"the window did not end at its place: {rest_progress}"
            )
        else:
            assert dock.reader.pose(end, still_inside=False) is None, (
                "the window is on the screen after it went into the dock"
            )
        if abs(at - share) < 0.22:
            return
    pytest.fail(
        f"the request never met the {first} near {share:.0%}; it landed at {[f'{value:.0%}' for value in landed]}"
    )


def test_the_motion_log_names_every_motion(start):
    """`window-motion::history` is what the tests above read; it answers JSON of the motions, in order, on the monotonic clock."""
    session = start()
    place(session, *AT, *SIZE)
    client = session.spawn(terminal_argv(), name="history")
    session.wait_until(lambda: motion_entries(session, "open") or None, 90, "the window to open")
    entries = history(session)
    assert json.dumps(entries)
    now = time.monotonic()
    assert all(0 <= now - started_at(e) < 600 for e in entries), entries
    assert [e["kind"] for e in entries] == ["open"]
    assert entries[0]["millis"] == 280.0
    client.end()
