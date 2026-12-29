"""A window that opens in the plugins desktop takes a click on its controls.

Each test starts the desktop as a person has it (the `window-frames`, `window-tools`, `dock` and `top-bar` plugins), opens one
application, clicks a control of its first screen with the virtual pointer, and checks that the application answered: the page it
shows changed. A press that lands on something over the window (a frame's handle, a catcher a card left open, a scrim) never
reaches the application, so the page stays as it was and the test fails; the failure message names what the compositor holds
at the point (the window under it and the keyboard focus).

The programs are the applications of this repository (`bingux-ui` windows, drawn with no title bar of their own) and, where the
session has it, GNOME Calendar, which the top bar's calendar card starts (a libadwaita window). Both renderers: `--renderer
software` and `--renderer gles`.
"""

from __future__ import annotations

import json
import os
import re
import shutil
from dataclasses import dataclass, replace
from pathlib import Path
import time

import pytest
from bxdesktop import Session
from bxdesktop.imaging import centre, ocr_available
from bxdesktop.kdl import Block, SessionConfig, native_plugin, shipped_block, shipped_plugin

pytestmark = pytest.mark.needs_gnoblin

WIDTH, HEIGHT = 1280, 720
# The plugins of the session (`gnoblin/bingux.kdl`) this file starts, by the name of their block and the library that has them.
PLUGINS = {
    "wallpaper": "wallpaper",
    "bingux-notifications": "notifications",
    "top-bar": "top-bar",
    "control-centre": "control-centre",
    "dock": "dock",
    "osd": "osd",
    "switcher": "switcher",
    "bingux-capture": "capture",
    "emoji": "emoji",
    "window-tools": "window-tools",
    "bingux-window-frames": "window-frames",
    "search": "search",
    "sidebar": "sidebar",
}
BAR_HEIGHT = 32
# `CC_TRACE=1` makes the programs this file starts log the Wayland protocol they speak (the pointer events the window hears).
CLIENT_TRACE = {"WAYLAND_DEBUG": "1"} if os.environ.get("CC_TRACE") else {}
CLIENT_TRACE |= {"GSK_RENDERER": os.environ["CC_GSK"]} if os.environ.get("CC_GSK") else {}


@pytest.fixture
def start_desktop(request, plugin_stack, artifact_root):
    """A function that starts the desktop at a scale; every session it made is stopped afterwards."""
    sessions: list[Session] = []

    def start(scale: float = 1.0) -> Session:
        libraries = {name: plugin_stack.shell_plugin(f"bingux-shell-{crate}") for name, crate in PLUGINS.items()}
        missing = [name for name, library in libraries.items() if library is None]
        if missing:
            pytest.skip(f"not built: {', '.join(missing)} (`cargo build --manifest-path shell/Cargo.toml`)")
        if not ocr_available():
            pytest.skip("tesseract is not installed: these checks read the page text")
        name = f"app-clicks-{request.node.name}"
        blocks = (
            # What `gnoblin/bingux.kdl` turns on besides the shell's own plugins: windows stay clear of the bar and the dock
            # (`safe-areas`), and `window-state` with the settings the installed session gives it (the focus a new window may take,
            # edge tiling, the motion of a maximise).
            Block("safe-areas", switch=True),
            shipped_block("window-state"),
            shipped_plugin("bingux-window-frames", libraries["bingux-window-frames"]),
            *(
                native_plugin(plugin, library, **({"bar_height": BAR_HEIGHT} if plugin == "search" else {}))
                for plugin, library in libraries.items()
                if plugin != "bingux-window-frames"
            ),
        )
        session = Session(
            plugin_stack,
            artifact_root / name,
            name=name,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=SessionConfig(renderer=request.config.getoption("--renderer"), plugins=blocks),
            services=(),
            home_files={".config/bingux/bingux.toml": "[desktop]\n"},
            # Motion stays on, as a person has it: the card fades out while the program it started opens its window. The compositor
            # logs where each press goes (`wayland` at debug), which a failure of these tests is read from.
            env={"GNOBLIN_LOG": os.environ.get("GNOBLIN_LOG", "wayland:debug,*:info")},
        )
        sessions.append(session)
        session.shell_blocks = blocks
        session.scale = scale
        session.start()
        session.wait_until(
            lambda: all(
                next((r for r in session._gnoblin_json("plugin", "list") if r["name"] == plugin), {}).get("state")
                == "running"
                for plugin in PLUGINS
            ),
            30,
            "the plugins to run",
        )
        apply_scale(session, scale)
        return session

    yield start
    for session in sessions:
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


def apply_scale(session: Session, scale: float) -> None:
    """Gives the output WIDTH x HEIGHT logical pixels at `scale`, and returns once the desktop is drawn for it.

    The compositor takes the mode and the scale in one call, but each plugin lays its surfaces out again when it hears of the change,
    and a debug build on a busy machine takes long over that: a picture taken a second after the call showed the bar at half the
    width of the screen, the dock missing, and the window of the program started next never took the focus. So the wait is for what a
    person sees: the output reports its new size and scale, and the bar spans the picture.
    """
    output = session._objects("output")[0]["id"]
    # The output is WIDTH x HEIGHT logical pixels at any scale, as a screen of that size at a scale of two is for a person.
    mode = f"{round(WIDTH * scale)}x{round(HEIGHT * scale)}"
    session.gnoblinctl("output", "call", str(output), "apply", f"mode={mode}@60.000", f"scale={scale}")

    def applied():
        row = session._objects("output")[0]
        return (int(row["width"]), int(row["height"])) == (WIDTH, HEIGHT) and float(row.get("scale", scale)) == scale

    session.wait_until(applied, 60, f"the output to take {mode} at scale {scale}")
    session.relayout()
    session.wait_until(lambda: bar_spans(session.capture(), scale), 180, "the top bar to span the output")


def bar_spans(shot, scale: float) -> bool:
    """Whether the picture is the output's size at `scale` and the bar is drawn across all of it: the output is black until the plugin
    draws, so both ends of the bar's strip are lit once it has laid out for the whole width."""
    if shot.size != (round(WIDTH * scale), round(HEIGHT * scale)):
        return False
    width, bar, margin = shot.size[0], round(BAR_HEIGHT * scale), round(6 * scale)
    ends = ((0, 4), (width - 4, width))
    return all(max(shot.mean_colour((left, margin, right, bar - margin))) > 8 for left, right in ends)


def plugin_row(session: Session, name: str) -> dict:
    return next((row for row in session._gnoblin_json("plugin", "list") if row["name"] == name), {})


def write_config(session: Session, off: tuple[str, ...] = ()) -> None:
    """Writes `config.kdl` again with the plugins named in `off` switched off, and has Gnoblin read it: what an edit of the file does."""
    blocks = tuple(
        replace(block, settings=(*block.settings, ("enabled", False))) if block.name in off else block
        for block in session.shell_blocks
    )
    path = session.root / "home" / ".config" / "gnoblin" / "config.kdl"
    path.write_text(session.config_text(replace(session.config, plugins=blocks)))
    session.gnoblinctl("config", "reload")


def switch_off_and_on(session: Session, name: str) -> None:
    for want, off in (("disabled", (name,)), ("running", ())):
        write_config(session, off)
        session.wait_until(lambda: plugin_row(session, name).get("state") == want, 60, f"{name} to be {want}")


def rebuild(session: Session, name: str) -> None:
    """Replaces a plugin's library by a new file of the same bytes, as a build does (a new file moved into place), and waits for
    Gnoblin to load it as the next generation."""
    block = next(block for block in session.shell_blocks if block.name == name)
    library = next(Path(value) for key, value in block.settings if key == "path")
    generation = plugin_row(session, name).get("generation")
    fresh = library.with_name(f".{library.name}.rebuilt")
    shutil.copy2(library, fresh)
    os.replace(fresh, library)
    session.wait_until(
        lambda: (
            plugin_row(session, name).get("generation") != generation
            and plugin_row(session, name).get("state") == "running"
        ),
        60,
        f"{name} to load its rebuilt library",
    )


def holds(session: Session, window: dict) -> str:
    """What the compositor holds of the window, for a failure message."""
    rows = [
        {key: row.get(key) for key in ("id", "app_id", "title", "x", "y", "width", "height", "focused", "decoration")}
        for row in session.windows()
    ]
    return json.dumps({"window": window["id"], "windows": rows})


def box_of(session: Session, window: dict) -> tuple[int, int, int, int]:
    """The window's rectangle in the pixels of a screenshot (the compositor reports logical pixels)."""
    row = next(row for row in session.windows() if row["id"] == window["id"])
    left, top = session.size[0], session.size[1]
    scale = session.scale
    x, y = (int(row["x"]) - left) * scale, (int(row["y"]) - top) * scale
    return round(x), round(y), round(x + int(row["width"]) * scale), round(y + int(row["height"]) * scale)


def click_text_and_expect_change(session: Session, client, texts: str | tuple[str, ...], region_of_window) -> None:
    """Clicks the words `texts` in the part of the window `region_of_window` names, and checks the window's picture changed.

    With several words they are tried in order: a click on the control that is already selected changes nothing in a healthy window
    either, so the check passes at the first control whose click changes the picture and fails when none does.
    """
    texts = (texts,) if isinstance(texts, str) else texts
    # A program may replace its first window (the bingux-ui apps do, and the first closes before it maps): follow the newest window of
    # its application until that one has the focus. Looking once would name a first window that is gone a moment later.
    app_id = client.window.get("app_id")

    def newest_with_focus():
        same = [w for w in session.windows() if w.get("app_id") == app_id]
        newest = max(same, key=lambda w: int(w["id"]), default=None)
        return newest if newest and newest.get("focused") else None

    client.window = session.wait_until(newest_with_focus, 60, f"the newest window of {client.argv[0]} to take focus")
    time.sleep(0.6)  # the client learns of the focus a moment after the compositor sets it

    def shown():
        # The window is read again each time: a program maps its window, then the compositor sizes it (a maximised window fills the
        # room the bar and the dock leave), then its first picture is drawn.
        box = box_of(session, client.window)
        return box if session.capture().find_text(texts[0], region_of_window(box)) else None

    # A debug build on a busy machine takes a while to draw: wait for the words.
    try:
        box = session.wait_until(shown, 45, f"{texts[0]!r} to show in the window")
    except TimeoutError as error:
        session.screenshot("never-showed")
        raise AssertionError(
            f"{texts[0]!r} never showed in {region_of_window(box_of(session, client.window))}: {holds(session, client.window)}"
        ) from error
    region = region_of_window(box)
    clicked = []
    for text in texts:
        before = session.settled(box)
        found = before.find_text(text, region)
        assert found, f"{text!r} is not in {region} of the window: {holds(session, client.window)}"
        # A screenshot is in pixels, the pointer in logical coordinates.
        x, y = (
            round(side / session.scale) + origin for side, origin in zip(centre(found), session.size[:2], strict=True)
        )
        session.move(x, y, settle=0.5)
        session.click(x, y, settle=1.0)
        after = session.settled(box)
        session.screenshot("after-click")
        if after.changed_fraction(before, box) > 0.01:
            return
        clicked.append(f"{text!r} at ({x}, {y})")
    raise AssertionError(
        f"a click on {' and on '.join(clicked)} changed nothing in the window: {holds(session, client.window)}"
    )


def header_strip(box):
    left, top, right, _ = box
    return left, top, right, top + 120


@pytest.mark.parametrize("scale", [1.0, 2.0])
def test_bingux_calendar_takes_a_click(start_desktop, plugin_stack, scale):
    program = plugin_stack.binary("bingux-calendar")
    if program is None:
        pytest.skip("bingux-calendar is not built: `cargo build` in apps/calendar")
    session = start_desktop(scale)
    client = session.launch([str(program)], env=CLIENT_TRACE, title="Calendar", timeout=60)
    session.screenshot("opened")
    click_text_and_expect_change(session, client, "Month", header_strip)


@pytest.mark.parametrize("scale", [1.0, 2.0])
def test_gnome_calendar_takes_a_click(start_desktop, scale):
    if shutil.which("gnome-calendar") is None:
        pytest.skip("gnome-calendar is not installed")
    session = start_desktop(scale)
    client = session.launch(
        ["gnome-calendar"], env={"GTK_A11Y": "none", "NO_AT_BRIDGE": "1", **CLIENT_TRACE}, title="Calendar", timeout=60
    )
    session.screenshot("opened")
    click_text_and_expect_change(session, client, ("Week", "Month"), header_strip)


@pytest.mark.parametrize("scale", [1.0, 2.0])
def test_gnome_calendar_opened_from_the_clock_card_takes_a_click(start_desktop, scale):
    """The way a person gets there: the clock's card opens, its Open Calendar button starts GNOME Calendar, and a control of the new
    window gets a click. The card closes as the program starts, so what the card leaves behind (its catcher, the keyboard it held)
    is in play here and not in the tests above."""
    if shutil.which("gnome-calendar") is None:
        pytest.skip("gnome-calendar is not installed")
    session = start_desktop(scale)
    left, top, width, _ = session.size
    middle = left + width // 2
    session.click(middle, top + BAR_HEIGHT // 2, settle=1.0)
    session.screenshot("card-open")
    before = {window.get("id") for window in session.windows()}
    # The Open Calendar button is the icon at the right of the card's heading: the card is 384 px wide under the middle of the
    # bar, with 12 px of edge and 16 px of padding, and the heading is 56 px tall.
    session.click(middle + 192 - 40, top + BAR_HEIGHT + 2 + 40, settle=0.5)

    def opened():
        fresh = [w for w in session.windows() if w.get("id") not in before and "Calendar" in (w.get("title") or "")]
        return fresh[0] if fresh else None

    window = session.wait_until(opened, 60, "GNOME Calendar to open from the card")
    session.screenshot("opened")
    client = Opened(window, ["gnome-calendar"])
    click_text_and_expect_change(session, client, ("Week", "Month"), header_strip)


# The compositor's debug line for a button edge (`GNOBLIN_LOG=wayland:debug`): the plugin node the press picked and the window the node is.
PICK = re.compile(r"a pointer button and what it picked.* pressed=true .* window=(?:None|Some\(WindowId\((\d+)\)\))")


def presses_picked(session: Session, offset: int) -> list[int | None]:
    """The window each press since `offset` of the compositor's log picked: its number, or None when the press picked a plugin's node
    that is no window's, or nothing."""
    text = session.log_path("gnoblin.log").read_bytes()[offset:].decode(errors="replace")
    return [int(match.group(1)) if match.group(1) else None for match in map(PICK.search, text.splitlines()) if match]


def window_rect(row: dict) -> tuple[int, int, int, int]:
    return tuple(int(row[key]) for key in ("x", "y", "width", "height"))


def settled_row(
    session: Session, window: dict, rest: tuple[int, int, int, int] | None = None, *, wide: bool = False
) -> dict:
    """The compositor's row for the window once its rectangle has stopped changing for 1.5 s: a plugin that starts or stops gives the
    window a new work area (the dock's room), and the window follows over a motion.

    A rectangle that holds still is not yet the rectangle the desktop leaves: a plugin that has just started reserves its room a moment
    after it reports `running` (the dock reserves 104 px at the bottom), and until then the window keeps the taller rectangle. Presses
    placed by that rectangle land on the plugin's own surface once it has reserved: a press on the dock's entry for the window
    minimises it, and every press after goes to the desktop under the minimised window. With `rest`, the rectangle the window has with
    every plugin running, the row is returned only once the window is there. With `wide`, only a rectangle as wide as the output counts:
    a maximised window reaches it as its motion ends, so the rectangle that holds still part way through the motion is not taken."""
    seen: list[tuple] = []

    def still():
        row = next(row for row in session.windows() if row["id"] == window["id"])
        seen.append(window_rect(row))
        held = len(seen) >= 4 and len(set(seen[-4:])) == 1
        return row if held and (rest is None or seen[-1] == rest) and (not wide or seen[-1][2] == WIDTH) else None

    what = "the window to stop moving" if rest is None else f"the window to rest at {rest}"
    try:
        return session.wait_until(still, 60, what, interval=0.5)
    except TimeoutError as error:
        raise TimeoutError(f"{error}; it was at {seen[-1] if seen else None}") from error


def minimised_by_the_compositor(session: Session, window: dict) -> bool | None:
    """Whether the compositor last configured the window minimised (its log line for a plugin's state of the window), or None when it
    never logged one. The window rows do not carry the state."""
    text = session.log_path("gnoblin.log").read_text(errors="replace")
    states = re.findall(rf"window=WindowId\({window['id']}\) maximised=\w+ fullscreen=\w+ minimised=(true|false)", text)
    return states[-1] == "true" if states else None


def clicks_reach_the_window(
    session: Session, window: dict, rest: tuple[int, int, int, int] | None = None
) -> str | None:
    """Clicks five points of a window (under the header, the middle, both sides, above the bottom edge) and checks that the compositor
    gave each press to that window. Returns what went wrong, or None. `rest` is the rectangle the window has once every plugin runs
    ([`settled_row`])."""
    row = settled_row(session, window, rest)
    x, y, width, height = window_rect(row)
    points = [
        (x + width // 2, y + 60),
        (x + width // 2, y + height // 2),
        (x + 40, y + height // 2),
        (x + width - 40, y + height // 2),
        (x + width // 2, y + height - 40),
    ]
    offset = session.log_path("gnoblin.log").stat().st_size
    for point in points:
        session.move(*point, settle=0.3)
        session.click(*point, settle=0.3)
    picked = presses_picked(session, offset)
    if picked != [int(row["id"])] * len(points):
        minimised = minimised_by_the_compositor(session, window)
        return (
            f"presses at {points} went to windows {picked}, not to window {row['id']} "
            f"(the compositor last configured it minimised: {minimised}): {holds(session, window)}"
        )
    return None


def open_maximised_terminal(session: Session, name: str):
    """A terminal that opens maximised, as GNOME Calendar does: the work area is the window's, and the motion of a maximise plays. Its
    program sleeps for an hour: the window of a long sweep outlives any shorter sleep, and closes on its own when the program ends."""
    client = session.launch(["foot", "-T", name, "-a", name, "--maximized", "sleep", "3600"], title=name, timeout=60)
    session.wait_focused(client, timeout=60)
    session.wait_until(
        lambda: next(w for w in session.windows() if w["id"] == client.window["id"])["height"] > HEIGHT // 2,
        30,
        f"{name} to grow to the work area",
    )
    time.sleep(1.0)  # the motion of a maximise ends on its target
    return client


@pytest.mark.parametrize("how", ["switched-off-and-on", "rebuilt"])
def test_no_plugin_leaves_a_node_over_a_window(start_desktop, how):
    """A plugin that stops or reloads takes everything it made with it. One session, every plugin in turn: a maximised terminal
    opens, the plugin is switched off and on (or its library replaced, as a build does), a second maximised terminal opens, and the
    compositor's trace of where each press goes must name the terminal's own window for clicks on both. A plugin node left over
    either window would be named there, by the press that landed on it."""
    session = start_desktop(2.0)
    first = open_maximised_terminal(session, "first")
    # What the window measures with every plugin running: after a plugin starts again, the presses wait for the window to be back here.
    rest = window_rect(settled_row(session, first.window, wide=True))
    failed = {}
    for name in PLUGINS:
        if how == "rebuilt":
            rebuild(session, name)
        else:
            switch_off_and_on(session, name)
        # One window at a time: a press goes to the window on top.
        problem = clicks_reach_the_window(session, first.window, rest)
        if problem:
            failed[f"{name}, the window that was open"] = problem
        second = open_maximised_terminal(session, f"after-{name}")
        problem = clicks_reach_the_window(session, second.window, rest)
        if problem:
            failed[f"{name}, the window opened after"] = problem
        wait_gone(session, second)
    assert not failed, f"after {how}, a press did not reach the window: {json.dumps(failed, indent=2)}"


def wait_gone(session: Session, client) -> None:
    """Ends the program of `client` with SIGTERM (not `gnoblinctl window call ID close`, which once closed another window than the one
    named) and waits until its window is gone from the compositor's list."""
    window = client.window
    pid = window.get("pid")
    if pid:
        session.run(["kill", "-TERM", str(pid)], check=False)
    else:
        session.note_killed(client.end(3.0))
    try:
        session.wait_until(lambda: all(row["id"] != window["id"] for row in session.windows()), 40, "the window to go")
    except TimeoutError as error:
        raise AssertionError(
            f"window {window['id']} stayed after its program was closed: {holds(session, window)}"
        ) from error


def window_state(session: Session, call: str) -> str:
    """What the window-state plugin answers to `window-state::CALL`, which acts on the window that has the keyboard."""
    return session.gnoblinctl("plugin", "call", f"window-state::{call}").strip()


def test_windows_that_were_minimised_maximised_and_closed_leave_nothing_over_the_next(start_desktop):
    """What a person does to windows before opening one more: a window is minimised and brought back, maximised and restored, a
    second is closed while it is still moving, a third is fullscreen and leaves it. The compositor's trace of where a press goes
    must still name the window of a program opened afterwards."""
    session = start_desktop(2.0)
    problems = {}

    def check(step: str, client) -> None:
        problem = clicks_reach_the_window(session, client.window)
        if problem:
            problems[step] = problem

    first = open_maximised_terminal(session, "first")
    window_state(session, "minimise")
    time.sleep(1.5)
    session.key("Super_L", "Shift_L", "h")
    session.wait_focused(first, timeout=30)
    time.sleep(1.5)
    check("after a minimise and a bring back", first)
    for _ in range(2):
        window_state(session, "maximise")
        time.sleep(1.2)
    check("after a maximise and a restore", first)
    window_state(session, "fullscreen")
    time.sleep(1.2)
    window_state(session, "fullscreen")
    time.sleep(1.2)
    check("after a fullscreen and back", first)

    second = open_maximised_terminal(session, "second")
    window_state(session, "maximise")  # restores it
    window_state(session, "close")  # while the restore still moves
    wait_gone(session, second)
    time.sleep(1.0)
    check("after a window closed while it moved", first)
    wait_gone(session, first)

    third = open_maximised_terminal(session, "third")
    check("a window opened after all of that", third)
    assert not problems, f"a press did not reach the window: {json.dumps(problems, indent=2)}"


def window_row(session: Session, window: dict) -> dict:
    return next(row for row in session.windows() if row["id"] == window["id"])


def test_a_window_that_answers_again_after_the_not_responding_dialog_takes_clicks(start_desktop):
    """A program that is busy for a few seconds as it starts (GNOME Calendar loads its calendars before it answers) is marked not
    responding, and the dialog opens over it. When the program answers again with no one having touched the dialog, the dialog
    must go, and a press on the window must reach the window."""
    session = start_desktop(2.0)
    client = open_maximised_terminal(session, "stuck")
    pid = window_row(session, client.window)["pid"]
    session.run(["kill", "-STOP", str(pid)])
    try:
        session.wait_until(
            lambda: window_row(session, client.window).get("unresponsive"),
            90,
            "the compositor to mark the window not responding",
        )
        time.sleep(3.0)  # the dialog opens
        session.screenshot("not-responding")
    finally:
        session.run(["kill", "-CONT", str(pid)], check=False)
    session.wait_until(
        lambda: not window_row(session, client.window).get("unresponsive"),
        30,
        "the window to be marked as answering again",
    )
    time.sleep(3.0)
    session.screenshot("answering-again")
    problem = clicks_reach_the_window(session, client.window)
    assert problem is None, problem


@dataclass
class Opened:
    """A window a program of the session opened by itself, in the shape `click_text_and_expect_change` reads."""

    window: dict
    argv: list[str]
