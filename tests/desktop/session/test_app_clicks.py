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
import shutil
from dataclasses import dataclass
import time

import pytest
from bxdesktop import Session
from bxdesktop.imaging import centre, ocr_available
from bxdesktop.kdl import Block, SessionConfig, native_plugin, shipped_plugin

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
        session = Session(
            plugin_stack,
            artifact_root / name,
            name=name,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=SessionConfig(
                renderer=request.config.getoption("--renderer"),
                plugins=(
                    # What `gnoblin/bingux.kdl` turns on besides the shell's own plugins: windows stay clear of the bar and the dock
                    # (`safe-areas`), and a window may take the focus when it opens.
                    Block("safe-areas", switch=True),
                    Block("window-state", (("focus-new-windows", "allow"), ("edge-tiling", True))),
                    shipped_plugin("bingux-window-frames", libraries["bingux-window-frames"]),
                    *(
                        native_plugin(plugin, library, **({"bar_height": BAR_HEIGHT} if plugin == "search" else {}))
                        for plugin, library in libraries.items()
                        if plugin != "bingux-window-frames"
                    ),
                ),
            ),
            services=(),
            home_files={".config/bingux/bingux.toml": "[desktop]\n"},
            # Motion stays on, as a person has it: the card fades out while the program it started opens its window.
            env={},
        )
        sessions.append(session)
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
        output = session._objects("output")[0]["id"]
        # The output is WIDTH x HEIGHT logical pixels at any scale, as a screen of that size at a scale of two is for a person.
        mode = f"{round(WIDTH * scale)}x{round(HEIGHT * scale)}"
        session.gnoblinctl("output", "call", str(output), "apply", f"mode={mode}@60.000", f"scale={scale}")
        session.relayout()
        time.sleep(1.0)
        return session

    yield start
    for session in sessions:
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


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
    # A program may replace its first window (the bingux-ui apps do): follow the newest window of its application.
    same = [w for w in session.windows() if w.get("app_id") == client.window.get("app_id")]
    client.window = max(same, key=lambda w: int(w["id"]))
    session.wait_focused(client, timeout=60)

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


@dataclass
class Opened:
    """A window a program of the session opened by itself, in the shape `click_text_and_expect_change` reads."""

    window: dict
    argv: list[str]
