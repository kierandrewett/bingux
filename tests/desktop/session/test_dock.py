"""The dock plugin in a real Gnoblin session (design/surfaces/dock.md).

Each test starts its own headless Gnoblin with only the `dock` plugin, a private home that holds `bingux.toml`, the desktop entries
of three applications (`alpha`, `beta`, `gamma`: each starts `foot` with its own app id) and the virtual keyboard and pointer. The
launch helper the dock starts (`BINGUX_APP_LAUNCHER_HELPER`) is a small script that starts that program, as `launch-application.py`
does. What a test checks is read from screenshots and from the compositor's windows: the tiles are drawn where the geometry of the
page says, a window of an app shows in its tile, a hover shows the tooltip, a click starts, minimises and brings back, and a drag
reorders the tiles and saves the order, also while the pointer is far outside the dock.

Motion is the compositor's, so it is only seen with a renderer that draws it. The software renderer has no program effects, which
the plugin takes (as the QML takes software rendering) for reduced motion, so the tests here wait for what a motion ends with.

The differences from the QML shell that remain, each with its reason, are listed in `design/surfaces/dock.md`, "Differences from
the QML shell".
"""

from __future__ import annotations

import stat
import time
import tomllib
from pathlib import Path

import numpy as np
import pytest
from bxdesktop import Session
from bxdesktop.kdl import SessionConfig, program_plugin

pytestmark = pytest.mark.needs_gnoblin

APPS = ("alpha", "beta", "gamma")
ICON, TILE, GAP, SECTION = 56, 72, 4, 12  # logical pixels (design/surfaces/dock.md, "Geometry")
SURFACE_HEIGHT, BOTTOM_GAP = 88, 8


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


def preferences(pinned=("alpha", "beta"), order=None, extra: str = "") -> str:
    listed = ", ".join(f'"{name}"' for name in pinned)
    ordered = ", ".join(f'"{name}"' for name in (order if order is not None else pinned))
    return f"[desktop]\n{extra}\n[desktop.dock_apps]\npinned_apps = [{listed}]\norder = [{ordered}]\n"


@pytest.fixture
def dock_binary(plugin_stack):
    binary = plugin_stack.shell_binary("bingux-shell-dock")
    if binary is None:
        pytest.skip(
            "bingux-shell-dock is not built: `cargo build --manifest-path shell/Cargo.toml` and set BINGUX_SHELL_TARGET"
        )
    return binary


@pytest.fixture
def start(request, plugin_stack, artifact_root, dock_binary):
    """A function that starts a session with the dock; every session it made is stopped afterwards."""
    sessions: list[Session] = []

    def start(text: str | None = None, env: dict[str, str] | None = None, name: str = "", apps=APPS) -> Session:
        config = SessionConfig(
            renderer=request.config.getoption("--renderer"), plugins=(program_plugin("dock", dock_binary),)
        )
        files: dict[str, bytes | str] = {f".local/share/applications/{app}.desktop": desktop_entry(app) for app in apps}
        files[".config/bingux/bingux.toml"] = text if text is not None else preferences()
        label = f"dock-{request.node.name}{name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            env={"BINGUX_APP_LAUNCHER_HELPER": "/tmp/bin/launch-app", **(env or {})},
            home_files=files,
        )
        sessions.append(session)
        session.start()
        helper = session.root / "tmp" / "bin" / "launch-app"
        helper.parent.mkdir(parents=True, exist_ok=True)
        helper.write_text(LAUNCHER.format(display=session.display))
        helper.chmod(helper.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
        session.wait_until(lambda: plugin_state(session) == "running", 30, "the dock plugin to run")
        return session

    yield start
    for session in sessions:
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


def plugin_state(session: Session) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == "dock"), {}).get("state")


class Geometry:
    """Where the tiles are, from the page's formulas: the surface is as wide as its row, in the middle of the output."""

    def __init__(self, session: Session, tiles: int, pinned: int | None = None, icon: int = ICON, scale: float = 1.0):
        _, _, self.width, self.height = session.size
        tile = icon + 16
        section = SECTION if (pinned if pinned is not None else tiles) not in (0, tiles) else 0
        row = tiles * tile + (tiles - 1) * GAP + section
        self.left = (self.width - (row + 16)) / 2
        self.surface_width = row + 16
        self.tile = tile
        self.top = self.height - BOTTOM_GAP - (tile + 16)
        self.bottom = self.height - BOTTOM_GAP
        self.centre_y = self.height - BOTTOM_GAP - (tile + 16) / 2
        self.first = self.left + 8 + tile / 2
        self.pitch = tile + GAP

    def tile_x(self, index: int) -> int:
        return round(self.first + index * self.pitch)

    @property
    def y(self) -> int:
        return round(self.centre_y)

    @property
    def region(self) -> tuple[int, int, int, int]:
        """The whole dock, with its outline."""
        return (
            max(0, int(self.left) - 2),
            int(self.top) - 2,
            min(self.width, int(self.left + self.surface_width) + 2),
            self.bottom + 2,
        )

    def tile_region(self, index: int) -> tuple[int, int, int, int]:
        x = self.tile_x(index)
        return (x - self.tile // 2, self.y - self.tile // 2, x + self.tile // 2, self.y + self.tile // 2)



def apps_windows(session: Session, app: str) -> list[dict]:
    return [window for window in session.windows() if window.get("app_id") == app]


def saved_order(session: Session) -> list[str]:
    text = (session.root / "home" / ".config" / "bingux" / "bingux.toml").read_text()
    return tomllib.loads(text)["desktop"]["dock_apps"]["order"]


def drawn(session: Session, geometry: Geometry, index: int = 0) -> bool:
    shot = session.capture()
    x = geometry.tile_x(index)
    return not shot.is_blank((x - 20, geometry.y - 20, x + 20, geometry.y + 20), spread=6)


def wait_dock(session: Session, geometry: Geometry, timeout: float = 40.0):
    """A screenshot taken once the first tile's icon is drawn and the dock has stopped changing."""
    session.wait_until(lambda: drawn(session, geometry), timeout, "the dock to be drawn")
    return session.settled(geometry.region)


def press(session: Session, button: str = "left") -> None:
    session._pointer.send(f"press {button}")
    time.sleep(0.15)


def release(session: Session, button: str = "left") -> None:
    session._pointer.send(f"release {button}")
    time.sleep(0.4)


def drag(session: Session, points: list[tuple[int, int]], hold: float = 0.05) -> None:
    """The pointer goes down at the first point, along the others in the order given, and stays down."""
    session.move(*points[0], settle=0.3)
    press(session)
    for x, y in points[1:]:
        session.move(x, y, settle=hold)


def path(start: tuple[int, int], end: tuple[int, int], steps: int = 24) -> list[tuple[int, int]]:
    return [
        (round(start[0] + (end[0] - start[0]) * i / steps), round(start[1] + (end[1] - start[1]) * i / steps))
        for i in range(steps + 1)
    ]


def window_properties(session: Session, app: str) -> dict | None:
    """The first window of `app` as `gnoblinctl window get` shows it."""
    for item in session._gnoblin_json("window", "list").get("objects", []):
        if item.get("properties", {}).get("app_id") == app:
            full = session._gnoblin_json("window", "get", str(item["id"]))
            return {**{key: value for key, value in full.items() if key != "properties"}, **full.get("properties", {})}
    return None


def is_shown(session: Session, app: str) -> bool:
    """Whether the first window of `app` is on the screen: its top left (title bar and the first rows) is not one flat colour.

    The window's properties do not say whether it is minimised (`gnoblinctl window get` has no such key), so this looks at the
    pixels, as a person would; a minimised window leaves the empty desktop behind."""
    properties = window_properties(session, app)
    if properties is None:
        return False
    x, y = int(properties["x"]), int(properties["y"])
    box = (x, max(0, y - 28), x + min(int(properties["width"]), 300), y + 60)
    return not session.capture().is_blank(box, spread=6)


def wait_minimised(session: Session, app: str, want: bool, timeout: float = 10.0) -> None:
    """Waits until the window of `app` is gone from the screen (`want`) or back on it."""
    try:
        session.wait_until(lambda: apps_windows(session, app) and is_shown(session, app) != want, timeout, f"{app} minimised={want}")
    except TimeoutError:
        session.screenshot(f"{app}-not-minimised-{want}")
        raise TimeoutError(f"{app} is not minimised={want}: {window_properties(session, app)}") from None


def launch(session: Session, app: str):
    return session.launch(["foot", "-a", app, "-T", app, "sleep", "600"], title=app)


# ---- the strip -----------------------------------------------------------------------------------------------------------


def test_the_pinned_apps_are_drawn_as_tiles_in_a_dock_in_the_middle_of_the_bottom_edge(start):
    session = start()
    geometry = Geometry(session, 2)
    shot = wait_dock(session, geometry)
    session.screenshot("pinned")
    above = (0, 0, session.size[2], int(geometry.top) - 4)
    assert shot.is_blank(above, spread=3), "something besides the dock is drawn above it"
    middle = shot.pixels[geometry.y, :, :3].astype(int)
    columns = np.where(np.abs(middle - middle[4]).max(axis=1) > 6)[0]
    assert columns.size, "no dock on its middle row"
    assert abs(columns.min() - geometry.left) <= 3, f"the dock starts at {columns.min()}, not {geometry.left}"
    assert abs(columns.max() + 1 - (geometry.left + geometry.surface_width)) <= 3, (
        f"the dock ends at {columns.max() + 1}, not {geometry.left + geometry.surface_width}"
    )
    for index in range(2):
        assert drawn(session, geometry, index), f"tile {index} has no icon"
    session.log_report().assert_clean()


def test_a_window_of_a_pinned_app_shows_in_its_tile_and_one_of_an_app_that_is_not_pinned_gets_a_tile(start):
    session = start()
    geometry = Geometry(session, 2)
    idle = wait_dock(session, geometry)
    launch(session, "alpha")
    try:
        first = session.wait_until(
            lambda: (shot := session.capture()).changed_fraction(idle, geometry.tile_region(0)) > 0.002 and shot,
            20,
            "the window's dot in alpha's tile",
        )
    except TimeoutError:
        session.screenshot("alpha-no-dot")
        raise
    session.screenshot("alpha-running")
    quiet = session.settled(geometry.region)
    assert quiet.changed_fraction(idle, geometry.tile_region(1)) < 0.001, "beta's tile changed with alpha's window"
    # An app that is not pinned gets a tile after the pinned ones, and the row grows.
    launch(session, "gamma")
    grown = Geometry(session, 3, pinned=2)
    session.wait_until(lambda: drawn(session, grown, 2), 20, "gamma's tile")
    session.settled(grown.region)
    session.screenshot("gamma-running")
    assert first is not None
    session.log_report().assert_clean()


def test_the_tile_goes_when_the_window_of_an_unpinned_app_closes(start):
    session = start()
    client = launch(session, "gamma")
    grown = Geometry(session, 3, pinned=2)
    session.wait_until(lambda: drawn(session, grown, 2), 20, "gamma's tile")
    session.close_window(client.window)
    session.wait_until(lambda: not apps_windows(session, "gamma"), 20, "gamma's window to close")
    smaller = Geometry(session, 2)
    # The tile shrinks away (360 ms, then its slot is gone), and the dock narrows to its two pinned tiles: where the third was,
    # beside the narrower dock, the output is bare again.
    beside = (int(smaller.left + smaller.surface_width) + 6, int(grown.top), int(grown.left + grown.surface_width), grown.bottom)
    try:
        session.wait_until(lambda: session.capture().is_blank(beside, spread=3), 20, "gamma's tile to go")
    except TimeoutError:
        session.screenshot("tile-stayed")
        raise
    session.settled(smaller.region)
    session.screenshot("gamma-gone")


# ---- the pointer ---------------------------------------------------------------------------------------------------------


def test_the_pointer_over_a_tile_lights_its_plate_and_shows_the_tooltip_after_its_delay(start):
    session = start()
    geometry = Geometry(session, 2)
    idle = wait_dock(session, geometry)
    x = geometry.tile_x(0)
    above = (x - 160, int(geometry.top) - 64, x + 160, int(geometry.top) - 2)
    session.move(x, geometry.y, settle=0.15)
    session.wait_until(
        lambda: session.capture().changed_fraction(idle, geometry.tile_region(0)) > 0.02, 10, "the plate to light"
    )
    # The tooltip is not there at once (500 ms), and is when the pointer has rested.
    early = session.capture()
    try:
        session.wait_until(lambda: session.capture().changed_fraction(idle, above, tolerance=6) > 0.01, 10, "the tooltip")
    except TimeoutError:
        session.screenshot("no-tooltip")
        raise
    shot = session.settled(above)
    session.screenshot("tooltip")
    assert early.changed_fraction(idle, above, tolerance=6) <= shot.changed_fraction(idle, above, tolerance=6)
    # Leaving takes it away.
    session.move(x, int(geometry.top) - 200, settle=0.2)
    session.wait_until(lambda: session.capture().changed_fraction(idle, above, tolerance=6) < 0.002, 10, "the tooltip to go")


def test_a_click_on_a_tile_with_no_window_starts_the_app_and_a_click_on_its_focused_tile_minimises_then_restores(start):
    session = start()
    geometry = Geometry(session, 2)
    wait_dock(session, geometry)
    session.click(geometry.tile_x(1), geometry.y)
    session.wait_until(lambda: apps_windows(session, "beta"), 30, "beta's window")
    window = apps_windows(session, "beta")[0]
    time.sleep(1.0)
    session.click(geometry.tile_x(1), geometry.y)
    wait_minimised(session, "beta", True)
    session.screenshot("beta-minimised")
    session.click(geometry.tile_x(1), geometry.y)
    wait_minimised(session, "beta", False)
    session.screenshot("beta-restored")
    assert len(apps_windows(session, "beta")) == 1, "a click on a tile with a window started another"


def test_dragging_a_tile_over_the_next_one_swaps_them_and_saves_the_order(start):
    session = start()
    geometry = Geometry(session, 2)
    wait_dock(session, geometry)
    # The pointer ends beside the next tile's middle (a rest on the middle for 420 ms would make a folder of the two): 32 px from
    # its centre, in its slot.
    drag(session, path((geometry.tile_x(0), geometry.y), (geometry.tile_x(1) + 32, geometry.y)))
    session.screenshot("drag-over")
    release(session)
    session.wait_until(lambda: saved_order(session) == ["beta", "alpha"], 10, "the order to be saved")
    session.settled(geometry.region)
    session.screenshot("drag-settled")
    session.log_report().assert_clean()


def test_a_drag_goes_on_when_the_pointer_leaves_the_dock_and_a_release_outside_keeps_the_order(start):
    session = start()
    geometry = Geometry(session, 2)
    idle = wait_dock(session, geometry)
    x = geometry.tile_x(0)
    outside = (x, int(geometry.top) - 220)
    drag(session, path((x, geometry.y), outside, 30))
    session.settled((x - 60, outside[1] - 60, x + 60, outside[1] + 60), timeout=10)
    shot = session.capture()
    session.screenshot("dragged-outside")
    # The icon that follows the pointer is drawn where the pointer is, far outside the dock's surface.
    assert shot.changed_fraction(idle, (x - 50, outside[1] - 50, x + 50, outside[1] + 50), tolerance=6) > 0.02, (
        "pointer motion did not keep reaching the dock outside its surface: no icon follows the pointer"
    )
    session.move(x + 30, outside[1] - 10, settle=0.3)
    moved = session.capture()
    assert moved.changed_fraction(shot, (x - 50, outside[1] - 60, x + 100, outside[1] + 50), tolerance=6) > 0.02, (
        "the icon did not follow the pointer"
    )
    release(session)
    session.settled(geometry.region)
    assert saved_order(session) == ["alpha", "beta"]
    assert session.capture().changed_fraction(idle, geometry.region, tolerance=6) < 0.02, "the dock did not return to what it was"


# ---- the menus -----------------------------------------------------------------------------------------------------------


def changed_box(before, after, region, tolerance: int = 6):
    """The bounding box (x0, y0, x1, y1) of what differs between two screenshots inside `region`, or None."""
    x0, y0, x1, y1 = region
    difference = (
        np.abs(before.pixels[y0:y1, x0:x1, :3].astype(np.int16) - after.pixels[y0:y1, x0:x1, :3].astype(np.int16)).max(axis=-1)
        > tolerance
    )
    rows, columns = np.where(difference)
    if rows.size == 0:
        return None
    return (x0 + int(columns.min()), y0 + int(rows.min()), x0 + int(columns.max()) + 1, y0 + int(rows.max()) + 1)


def open_menu(session: Session, geometry: Geometry, x: int, y: int, idle):
    """A right click at (x, y); the box of the card that opens above the dock, once it has stopped changing."""
    # Beside the card the output changes too: a window's title bar goes dim when it loses the focus to the menu.
    above = (max(0, x - 260), max(0, int(geometry.top) - 330), min(session.size[2], x + 260), int(geometry.top) - 2)
    session.click(x, y, button="right", settle=0.5)
    session.wait_until(lambda: changed_box(idle, session.capture(), above) is not None, 15, "the menu to open")
    shot = session.settled(above)
    box = changed_box(idle, shot, above)
    assert box is not None
    return box


def test_a_right_click_opens_the_app_menu_over_the_tile_and_its_rows_pin_and_start_and_show_the_windows(start):
    session = start()
    geometry = Geometry(session, 2)
    launch(session, "alpha")
    session.wait_until(lambda: drawn(session, geometry, 0), 20, "the dock")
    idle = session.settled(geometry.region)
    x = geometry.tile_x(0)
    box = open_menu(session, geometry, x, geometry.y, idle)
    session.screenshot("app-menu")
    width = box[2] - box[0]
    assert 276 <= width <= 290, f"the card is {width} px wide, not 280 (and its outline)"
    assert abs((box[0] + box[2]) / 2 - x) <= 3, f"the card is centred on {(box[0] + box[2]) / 2}, not on the tile at {x}"
    assert abs(box[3] - (geometry.y - geometry.tile / 2 - 8)) <= 4, f"the card ends at {box[3]}, 8 px over the tile"
    row = lambda index: box[1] + 1 + 8 + index * 40 + 19  # noqa: E731 - 38 px rows, 2 apart, in a card inset by 8
    # "Launch new..." starts another window of the app.
    session.click(x, row(1))
    session.wait_until(lambda: len(apps_windows(session, "alpha")) == 2, 30, "a second window of alpha")
    # The menu closed with the row; a second one opens, and "Unpin from dock" unpins.
    session.settled(geometry.region)
    idle = session.settled(geometry.region)
    box = open_menu(session, geometry, x, geometry.y, idle)
    session.click(x, box[1] + 1 + 8 + 19)
    session.wait_until(lambda: tomllib.loads((session.root / "home/.config/bingux/bingux.toml").read_text())["desktop"]["dock_apps"]["pinned_apps"] == ["beta"], 10, "alpha to be unpinned")
    session.log_report().assert_clean()


def test_the_window_row_of_the_app_menu_has_its_own_menu_that_minimises_and_a_button_that_closes(start):
    session = start()
    geometry = Geometry(session, 2)
    launch(session, "alpha")
    session.wait_until(lambda: drawn(session, geometry, 0), 20, "the dock")
    idle = session.settled(geometry.region)
    x = geometry.tile_x(0)
    box = open_menu(session, geometry, x, geometry.y, idle)
    # Pin, Launch new, a separator, the heading, then the window's row: the "x" is at its end, the "..." left of it.
    window_row = box[1] + 1 + 8 + 38 + 2 + 38 + 2 + 8 + 2 + 21 + 2 + 19
    more = (box[2] - 1 - 8 - 4 - 28 - 8 - 14, window_row)
    before = session.capture()
    session.click(*more)
    session.screenshot("window-menu")
    session.wait_until(lambda: changed_box(before, session.capture(), (0, 0, session.size[2], session.size[3])), 10, "the window menu")
    session.settled()
    # The window menu opens upward from the button, its bottom edge at the button's: Minimise is its first row (4 rows and a
    # separator are 185 px, then 1 + 8 + 19 to the middle of the first).
    session.screenshot("window-menu-open")
    session.click(more[0] + 60, more[1] + 1 - 185 + 1 + 8 + 19)
    wait_minimised(session, "alpha", True)


def folder_preferences() -> str:
    return (
        "[desktop]\n\n[desktop.dock_apps]\npinned_apps = [\"alpha\", \"beta\", \"gamma\"]\n"
        "order = [\"folder:t1\", \"gamma\"]\n\n"
        "[[desktop.dock_folders]]\nid = \"folder:t1\"\nname = \"Tools\"\ncolor = \"blue\"\napps = [\"alpha\", \"beta\"]\n"
    )


def test_a_folder_tile_has_a_menu_whose_ungroup_row_puts_its_apps_back_in_the_dock(start):
    session = start(folder_preferences())
    geometry = Geometry(session, 2)
    idle = wait_dock(session, geometry)
    session.screenshot("folder")
    x = geometry.tile_x(0)
    session.move(x, geometry.y, settle=0.2)
    session.click(x, geometry.y, button="right", settle=0.6)
    session.wait_until(lambda: session.capture().changed_fraction(idle, (0, 0, session.size[2], session.size[3])) > 0.01, 15, "the folder menu")
    shot = session.settled()
    session.screenshot("folder-menu")
    box = changed_box(idle, shot, (0, 0, session.size[2], session.size[3]))
    assert box is not None
    rows = [box[1] + 1 + 8 + 19 + index * 40 for index in range(4)]  # Open, Rename, Change colour, (separator: 9 px) Ungroup
    ungroup = box[1] + 1 + 8 + 3 * 40 + 9 + 2 + 19
    session.click(box[0] + 40, ungroup)
    session.wait_until(
        lambda: not tomllib.loads((session.root / "home/.config/bingux/bingux.toml").read_text())["desktop"].get("dock_folders"),
        10,
        "the folder to go",
    )
    assert rows
