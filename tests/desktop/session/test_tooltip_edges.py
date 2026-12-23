"""The edges of the shell's tooltips in a real Gnoblin session.

A tooltip is a free card the plugin opens over the desktop: a rounded bubble in a buffer of its own. Everything in that buffer
outside the bubble's rounded shape is transparent, so whatever is behind the card must show through the four corners. The
compositor's own background is black, which would hide a black edge, so each test runs over a bright wallpaper and compares the
pixels outside the rounded shape with that wallpaper.

What is read: a screenshot of the output with the pointer resting on a control of the top bar (or a tile of the dock) once its
tooltip has shown, against a screenshot of the same place with the pointer away. The card's box is the box of what differs; the
cells of that box outside the bubble's 12 px rounded corners, where the bubble draws nothing, are checked to be the wallpaper
again.
"""

from __future__ import annotations

import math
import stat
import time

import numpy as np
import pytest
from bxdesktop import Session, backdrop
from bxdesktop.backdrop import WALLPAPER
from bxdesktop.kdl import SessionConfig, native_plugin
from bxdesktop.metricsfeed import MetricsFeed
from PIL import Image

pytestmark = pytest.mark.needs_gnoblin

# The bubble's corner radius in logical pixels (`Radius::Control`).
RADIUS = 12
# How far from the wallpaper a pixel may be and still be the wallpaper: a cell next to the rounded edge is a blend of both.
TOLERANCE = 10
BAR_HEIGHT = 32
MODE = "1920x1080@60"
# Controls of the top bar that show a tooltip, as the offset of each one's middle from the output's right edge (`test_top_bar.py`).
BAR_CONTROLS = {"bell": 24, "keyboard": 135}


def plugin_state(session: Session, name: str) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == name), {}).get("state")


def fake_program(session: Session, name: str, body: str) -> None:
    """A program in the session's PATH (`/tmp/bin`)."""
    program = session.root / "tmp" / "bin" / name
    program.parent.mkdir(parents=True, exist_ok=True)
    program.write_text(f"#!/bin/sh\n{body}\n")
    program.chmod(program.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


def width_of(session: Session) -> int:
    return session.size[2]


def centre(session: Session, control: str) -> tuple[int, int]:
    """The middle of a bar control in global logical pixels."""
    left, top, width, _ = session.size
    return left + width - BAR_CONTROLS[control], top + BAR_HEIGHT // 2


def under(session: Session, x: int) -> tuple[int, int, int, int]:
    """The strip under the bar where a tooltip of the control at `x` can be: 8 px under the bar, at most 320 px wide."""
    return (max(0, x - 200), BAR_HEIGHT + 2, min(width_of(session), x + 200), BAR_HEIGHT + 120)


def warm(session: Session) -> None:
    """Waits until the bar has what a running desktop has (the Wi-Fi link read and ten seconds of CPU history, after which the
    readout stops moving the controls to its left), then moves the pointer away."""
    session.wait_until(
        lambda: session.capture().distinct_colours((width_of(session) - 90, 0, width_of(session) - 66, 32)) > 3,
        30,
        "the Wi-Fi icon",
        interval=0.5,
    )
    time.sleep(max(0.0, 13 - (time.time() - session.feed.started)))
    session.move(width_of(session) // 2, session.size[3] // 2)
    time.sleep(1.0)


def idle(session: Session):
    """The output with the pointer away from the bar."""
    session.move(width_of(session) // 2, session.size[3] // 2)
    time.sleep(0.6)
    return session.capture()


@pytest.fixture(scope="module")
def binaries(plugin_stack):
    found = {crate: plugin_stack.shell_plugin(crate) for crate in ("bingux-shell-top-bar", "bingux-test-panel-peer")}
    missing = [crate for crate, path in found.items() if path is None]
    if missing:
        pytest.skip(
            f"{', '.join(missing)} is not built: `cargo build --manifest-path shell/Cargo.toml` and set BINGUX_SHELL_TARGET"
        )
    return found


@pytest.fixture(scope="module")
def bar(request, plugin_stack, artifact_root, binaries):
    """One session with the bar over a solid wallpaper, for the tests that only hover."""
    session = Session(
        plugin_stack,
        artifact_root / "tooltip-edges-bar",
        name="tooltip-edges-bar",
        gpu=request.config.getoption("--gpu"),
        desktop="plugins",
        config=SessionConfig(
            renderer=request.config.getoption("--renderer"),
            plugins=(
                backdrop.plugin(plugin_stack),
                native_plugin("top-bar", binaries["bingux-shell-top-bar"]),
                native_plugin("panel-peer", binaries["bingux-test-panel-peer"]),
            ),
        ),
        services=(),
        home_files=backdrop.HOME_FILES,
    )
    session.start()
    feed = MetricsFeed(session.root / "run" / "bingux" / "metrics-v1.sock")
    feed.start()
    session.feed = feed
    try:
        fake_program(session, "nmcli", "echo wlan0:wifi:connected")
        for name in ("wallpaper", "top-bar", "panel-peer"):
            session.wait_until(
                lambda name=name: plugin_state(session, name) == "running", 30, f"the {name} plugin to run"
            )
        output = session._objects("output")[0]["id"]
        session.gnoblinctl("output", "call", str(output), "apply", f"mode={MODE}", "scale=1")
        session.relayout()
        time.sleep(1.0)
        backdrop.show(session)
        warm(session)
        yield session
    finally:
        feed.close()
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


def outside_the_corners(box: tuple[int, int, int, int]):
    """The cells just outside the rounded shape of a bubble that fills `box`, as (x, y) of the screenshot.

    A corner of radius R is the quarter disc about the point R in from both sides; every cell of the corner square whose middle
    is farther than R + 0.75 from that point is outside the shape with room to spare for the antialiased edge.
    """
    left, top, right, bottom = box
    for x in range(left, right):
        for y in range(top, bottom):
            dx = max(left + RADIUS - (x + 0.5), 0, (x + 0.5) - (right - RADIUS))
            dy = max(top + RADIUS - (y + 0.5), 0, (y + 0.5) - (bottom - RADIUS))
            if dx > 0 and dy > 0 and math.hypot(dx, dy) > RADIUS + 0.75:
                yield x, y


def corner_report(shot, box, margin: int = 2) -> str:
    """The four corners of `box` as grids of RGB, to read when a check fails: one line a row, one cell a pixel."""
    left, top, right, bottom = box
    out = []
    for name, (x0, y0) in {
        "top left": (left - margin, top - margin),
        "top right": (right - 6 + margin, top - margin),
        "bottom left": (left - margin, bottom - 6 + margin),
        "bottom right": (right - 6 + margin, bottom - 6 + margin),
    }.items():
        out.append(name)
        for y in range(y0, y0 + 6):
            out.append("  " + " ".join("%02x%02x%02x" % tuple(shot.pixels[y, x]) for x in range(x0, x0 + 6)))
    return "\n".join(out)


def tooltip_box(shot, before, region):
    """The box of what differs from `before` in `region`: the card, and anything drawn around it."""
    return shot.changed_box(before, region, tolerance=6, min_run=12)


def assert_corners_are_wallpaper(session: Session, shot, box, what: str) -> None:
    left, top, right, bottom = box
    assert right - left > 2 * RADIUS and bottom - top > 2 * RADIUS, (
        f"{what}: the card is too small to be a bubble: {box}"
    )
    cells = list(outside_the_corners(box))
    assert cells, f"{what}: no cells outside the corners of {box}"
    pixels = np.array([shot.pixels[y, x] for x, y in cells]).astype(int)
    far = np.abs(pixels - np.array(WALLPAPER)).max(axis=1)
    bad = [(cells[i], tuple(int(v) for v in pixels[i])) for i in np.nonzero(far > TOLERANCE)[0]]
    if bad:
        session.screenshot(f"{what}-edges")
    assert not bad, (
        f"{what}: {len(bad)} of {len(cells)} pixels outside the bubble's rounded corners are not the wallpaper "
        f"{WALLPAPER}; the first few: {bad[:6]}\n{corner_report(shot, box)}"
    )


def hover_and_wait(session: Session, before, x: int, y: int, region):
    session.move(x, y)
    deadline = time.monotonic() + 8
    shot = None
    while time.monotonic() < deadline:
        shot = session.capture()
        if shot.changed_fraction(before, region) > 0.01:
            break
        time.sleep(0.2)
    else:
        session.screenshot("no-tooltip")
        raise AssertionError("no tooltip appeared")
    return session.settled(region, quiet=0.8)


@pytest.mark.parametrize("control", list(BAR_CONTROLS))
def test_a_top_bar_tooltip_leaves_the_desktop_showing_outside_its_rounded_corners(bar, control):
    session = bar
    before = idle(session)
    x, y = centre(session, control)
    region = under(session, x)
    shot = hover_and_wait(session, before, x, y, region)
    session.screenshot(f"hover-{control}")
    box = tooltip_box(shot, before, region)
    assert box is not None, f"the tooltip of {control} drew nothing"
    assert box[1] >= BAR_HEIGHT, f"the tooltip hangs under the bar, not in it: {box}"
    Image.fromarray(shot.pixels[box[1] - 8 : box[3] + 8, box[0] - 8 : box[2] + 8]).save(
        session.artefacts / "screenshots" / f"{control}-tooltip-crop.png"
    )
    assert_corners_are_wallpaper(session, shot, box, f"tooltip-of-{control}")
    padded = (box[0] - 4, box[1] - 4, box[2] + 4, box[3] + 4)
    black = backdrop.black_pixels(shot, padded)
    assert not black, f"{len(black)} black pixels in and around the tooltip of {control}: {black[:6]}"
    session.move(width_of(session) // 2, session.size[3] // 2)
    time.sleep(0.6)
    session.log_report().assert_clean()


# ---- the dock ---------------------------------------------------------------------------------------------------------------

DOCK_APPS = ("alpha", "beta")
# The dock's tile is 72 px with 4 px between tiles, in a surface 16 px wider than its row, 8 px up from the bottom edge
# (`design/surfaces/dock.md`, "Geometry"); a tooltip hangs above the surface.
TILE, TILE_GAP, BOTTOM_GAP = 72, 4, 8
SURFACE_HEIGHT = TILE + 16


def dock_preferences(home: str) -> str:
    names = ", ".join(f'"{name}"' for name in DOCK_APPS)
    return (
        f'[desktop]\nwallpaper = "{home}/{backdrop.PICTURE}"\n'
        f"[desktop.dock_apps]\npinned_apps = [{names}]\norder = [{names}]\n"
    )


def desktop_entry(name: str) -> str:
    return (
        "[Desktop Entry]\nType=Application\n"
        f"Name={name.capitalize()}\nExec=foot -a {name} -T {name} sleep 600\n"
        f"Icon=utilities-terminal\nStartupWMClass={name}\n"
    )


@pytest.fixture(scope="module")
def dock(request, plugin_stack, artifact_root):
    """One session with the dock over a solid wallpaper, for the tests that only hover a tile."""
    library = plugin_stack.shell_plugin("bingux-shell-dock")
    if library is None:
        pytest.skip(
            "bingux-shell-dock is not built: `cargo build --manifest-path shell/Cargo.toml` and set BINGUX_SHELL_TARGET"
        )
    files = dict(backdrop.HOME_FILES)
    files.update({f".local/share/applications/{name}.desktop": desktop_entry(name) for name in DOCK_APPS})
    session = Session(
        plugin_stack,
        artifact_root / "tooltip-edges-dock",
        name="tooltip-edges-dock",
        gpu=request.config.getoption("--gpu"),
        desktop="plugins",
        config=SessionConfig(
            renderer=request.config.getoption("--renderer"),
            plugins=(backdrop.plugin(plugin_stack), native_plugin("dock", library)),
        ),
        services=(),
        home_files=files,
    )
    session.start()
    try:
        for name in ("wallpaper", "dock"):
            session.wait_until(
                lambda name=name: plugin_state(session, name) == "running", 30, f"the {name} plugin to run"
            )
        output = session._objects("output")[0]["id"]
        session.gnoblinctl("output", "call", str(output), "apply", f"mode={MODE}", "scale=1")
        session.relayout()
        time.sleep(1.0)
        # The preferences name the solid picture and the pinned apps together: `backdrop.show` would write the picture alone.
        target = session.root / "home" / ".config" / "bingux" / "bingux.toml"
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(dock_preferences(session.home))

        def shown():
            shot = session.capture()
            width, height = shot.size
            middle = shot.region((width // 2 - 50, height // 2 - 50, width // 2 + 50, height // 2 - 20))
            return np.abs(middle.astype(int) - WALLPAPER).max() <= 3

        session.wait_until(shown, 30, "the solid wallpaper", interval=0.4)
        time.sleep(1.0)
        yield session
    finally:
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


@pytest.mark.parametrize("index", range(len(DOCK_APPS)))
def test_a_dock_tile_tooltip_leaves_the_desktop_showing_outside_its_rounded_corners(dock, index):
    session = dock
    width, height = width_of(session), session.size[3]
    row = len(DOCK_APPS) * TILE + (len(DOCK_APPS) - 1) * TILE_GAP
    first = (width - (row + 16)) / 2 + 8 + TILE / 2
    x = round(first + index * (TILE + TILE_GAP))
    y = round(height - BOTTOM_GAP - SURFACE_HEIGHT / 2)
    top = height - BOTTOM_GAP - SURFACE_HEIGHT
    region = (max(0, x - 200), top - 110, min(width, x + 200), top - 2)
    before = idle(session)
    shot = hover_and_wait(session, before, x, y, region)
    session.screenshot(f"hover-tile-{index}")
    box = tooltip_box(shot, before, region)
    assert box is not None, f"the tooltip of tile {index} drew nothing"
    assert box[3] <= top, f"the tooltip hangs above the dock, not in it: {box}"
    assert_corners_are_wallpaper(session, shot, box, f"tooltip-of-dock-tile-{index}")
    padded = (box[0] - 4, box[1] - 4, box[2] + 4, box[3] + 4)
    black = backdrop.black_pixels(shot, padded)
    assert not black, f"{len(black)} black pixels in and around the tooltip of tile {index}: {black[:6]}"
    session.move(width // 2, height // 2)
    time.sleep(0.6)
    session.log_report().assert_clean()
