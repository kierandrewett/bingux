"""The dock plugin in a real Gnoblin session (design/surfaces/dock.md).

Each test starts its own headless Gnoblin with only the `dock` plugin, a private home that holds `bingux.toml`, the desktop entries
of three applications (`alpha`, `beta`, `gamma`: each starts `foot` with its own app id) and the virtual keyboard and pointer. The
launch helper the dock starts (`BINGUX_APP_LAUNCHER_HELPER`) is a small script that starts that program, as
`bingux-helper launch-application` does. What a test checks is read from screenshots and from the compositor's windows: the tiles are drawn where the geometry of the
page says, a window of an app shows in its tile, a hover shows the tooltip, a click starts, minimises and brings back, and a drag
reorders the tiles and saves the order, also while the pointer is far outside the dock.

Motion is the compositor's, so it is only seen with a renderer that draws it. The software renderer has no program effects, which
the plugin takes (as the QML takes software rendering) for reduced motion, so the tests here wait for what a motion ends with.

The differences from the QML shell that remain, each with its reason, are listed in `design/surfaces/dock.md`, "Differences from
the QML shell".
"""

from __future__ import annotations

import json
import shutil
import stat
import subprocess
import time
import tomllib
from pathlib import Path

import numpy as np
import pytest
from bxdesktop import Session, dock_dots
from bxdesktop.dock_dots import saturation
from bxdesktop.kdl import Block, SessionConfig, native_plugin
from test_notifications import buttons_in, cards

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
# What `bingux-helper launch-application` does for the dock: starts the program of the desktop entry, detached.
export WAYLAND_DISPLAY={display}
echo "$@" >> /tmp/launches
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
    binary = plugin_stack.shell_plugin("bingux-shell-dock")
    if binary is None:
        pytest.skip(
            "libbingux_shell_dock.so is not built: `cargo build --manifest-path shell/Cargo.toml` and set BINGUX_SHELL_TARGET"
        )
    return binary


NOTIFICATIONS = "org.freedesktop.Notifications"
NOTIFICATIONS_OBJECT = "/org/freedesktop/Notifications"


def looking_at(session: Session) -> None:
    """A wait that times out keeps the screen as it was: what a person would have seen is the first thing to read."""
    waiting = session.wait_until

    def wait_until(check, timeout: float = 20.0, what: str = "the condition", interval: float = 0.25):
        try:
            return waiting(check, timeout, what, interval)
        except TimeoutError:
            slug = "".join(ch if ch.isalnum() else "-" for ch in what.lower())[:48].strip("-")
            session.screenshot(f"timed-out-{slug}")
            raise

    session.wait_until = wait_until  # type: ignore[method-assign]


@pytest.fixture
def start(request, plugin_stack, artifact_root, dock_binary):
    """A function that starts a session with the dock; every session it made is stopped afterwards."""
    sessions: list[Session] = []

    def start(
        text: str | None = None,
        env: dict[str, str] | None = None,
        name: str = "",
        apps=APPS,
        notifications: bool = False,
        notifications_first: bool = False,
        blocks: tuple[Block, ...] = (),
        extra_files: dict[str, bytes | str] | None = None,
        programs: dict[str, str] | None = None,
        dbus_services: dict[str, str] | None = None,
    ) -> Session:
        plugins = [native_plugin("dock", dock_binary)]
        if notifications:
            binary = plugin_stack.shell_plugin("bingux-shell-notifications")
            if binary is None:
                pytest.skip(
                    "libbingux_shell_notifications.so is not built: `cargo build --manifest-path shell/Cargo.toml`"
                )
            # The order of the config is the order the plugins start in: the dock asks for the export before it exists, or after.
            if notifications_first:
                plugins.insert(0, native_plugin("bingux-notifications", binary))
            else:
                plugins.append(native_plugin("bingux-notifications", binary))
        config = SessionConfig(renderer=request.config.getoption("--renderer"), plugins=tuple(plugins), blocks=blocks)
        files: dict[str, bytes | str] = {f".local/share/applications/{app}.desktop": desktop_entry(app) for app in apps}
        files.update(extra_files or {})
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
            env={
                "BINGUX_APP_LAUNCHER_HELPER": "/tmp/bin/launch-app",
                **(env or {}),
            },
            home_files=files,
            programs=programs or {},
            dbus_services=dbus_services or {},
        )
        sessions.append(session)
        session.start()
        looking_at(session)
        helper = session.root / "tmp" / "bin" / "launch-app"
        helper.parent.mkdir(parents=True, exist_ok=True)
        helper.write_text(LAUNCHER.format(display=session.display))
        helper.chmod(helper.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
        session.wait_until(lambda: plugin_state(session) == "running", 30, "the dock plugin to run")
        if notifications:
            session.wait_until(lambda: serving_notifications(session), 30, "Gnoblin to serve the notification name")
        return session

    yield start
    for session in sessions:
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


def serving_notifications(session: Session) -> bool:
    done = session.run(
        ["gdbus", "call", "--session", "--dest", NOTIFICATIONS, "--object-path", NOTIFICATIONS_OBJECT,
         "--method", f"{NOTIFICATIONS}.GetServerInformation"],
        check=False,
    )  # fmt: skip
    return done.returncode == 0 and "gnoblin" in done.stdout.lower()


def notify(
    session: Session,
    summary: str,
    body: str,
    app: str,
    entry: str,
    actions: tuple[str, ...] = (),
    resident: bool = False,
) -> None:
    """One notification over the session bus, as the application `app` of desktop entry `entry` sends it; `actions` is the
    protocol's flat list of keys and labels. An action closes a notification that is not `resident` (the protocol's hint)."""
    listed = "[" + ", ".join(f"'{item}'" for item in actions) + "]" if actions else "@as []"
    hints = f"'urgency': <byte 1>, 'desktop-entry': <'{entry}'>" + (", 'resident': <true>" if resident else "")
    session.run(
        ["gdbus", "call", "--session", "--dest", NOTIFICATIONS, "--object-path", NOTIFICATIONS_OBJECT,
         "--method", f"{NOTIFICATIONS}.Notify", "--", app, "0", "", summary, body, listed, f"{{{hints}}}", "0"]
    )  # fmt: skip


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
        session.wait_until(
            lambda: apps_windows(session, app) and is_shown(session, app) != want, timeout, f"{app} minimised={want}"
        )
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


def test_the_dock_has_its_fill_in_the_palette_of_its_renderer(start, request):
    """`Theme.shellSurface` over `Theme.bar`: opaque #181818 in the flat palette that software rendering gets, the 50 % glass of the
    bar over what is behind it (the empty session's black) with a renderer that blurs."""
    session = start()
    geometry = Geometry(session, 2)
    shot = wait_dock(session, geometry)
    # In the dock's padding, 4 px in from its left edge: no tile, and past the 1 px outline.
    colour = tuple(int(channel) for channel in shot.pixels[geometry.y, int(geometry.left) + 4, :3])
    session.screenshot("dock-fill")
    if request.config.getoption("--renderer") == "software":
        assert all(abs(channel - 24) <= 2 for channel in colour), f"the flat dock's fill is {colour}, not #181818"
    else:
        assert all(10 <= channel <= 17 for channel in colour), (
            f"the glass dock's fill over black is {colour}, not about 13"
        )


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
    beside = (
        int(smaller.left + smaller.surface_width) + 6,
        int(grown.top),
        int(grown.left + grown.surface_width),
        grown.bottom,
    )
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
        session.wait_until(
            lambda: session.capture().changed_fraction(idle, above, tolerance=6) > 0.01, 10, "the tooltip"
        )
    except TimeoutError:
        session.screenshot("no-tooltip")
        raise
    shot = session.settled(above)
    session.screenshot("tooltip")
    assert early.changed_fraction(idle, above, tolerance=6) <= shot.changed_fraction(idle, above, tolerance=6)
    # Leaving takes it away.
    session.move(x, int(geometry.top) - 200, settle=0.2)
    session.wait_until(
        lambda: session.capture().changed_fraction(idle, above, tolerance=6) < 0.002, 10, "the tooltip to go"
    )


def test_a_click_on_a_tile_with_no_window_starts_the_app_and_a_click_on_its_focused_tile_minimises_then_restores(start):
    session = start()
    geometry = Geometry(session, 2)
    wait_dock(session, geometry)
    session.click(geometry.tile_x(1), geometry.y)
    session.wait_until(lambda: apps_windows(session, "beta"), 30, "beta's window")
    time.sleep(1.0)
    session.click(geometry.tile_x(1), geometry.y)
    wait_minimised(session, "beta", True)
    session.screenshot("beta-minimised")
    session.click(geometry.tile_x(1), geometry.y)
    wait_minimised(session, "beta", False)
    session.screenshot("beta-restored")
    assert len(apps_windows(session, "beta")) == 1, "a click on a tile with a window started another"


def dot_strip(session: Session, geometry: Geometry, index: int = 0) -> tuple[int, list[int]] | None:
    """The strip of window dots under tile `index` as pixels show it (`bxdesktop.dock_dots`)."""
    return dock_dots.dot_strip(session.capture(), geometry.tile_x(index), geometry.y)


def test_the_dot_of_a_minimised_window_is_a_narrow_muted_one_and_the_restored_window_has_the_accent_pill_again(start):
    session = start()
    geometry = Geometry(session, 2)
    wait_dock(session, geometry)
    launch(session, "alpha")
    session.wait_until(lambda: dot_strip(session, geometry), 20, "alpha's dot")
    session.wait_until(
        lambda: (strip := dot_strip(session, geometry)) is not None and strip[0] >= 12,
        10,
        "the focused window's wide dot",
    )
    columns, colour = dot_strip(session, geometry)
    session.screenshot("alpha-focused-dot")
    # The focused window is a 16 px pill in the accent: the accent is saturated, the muted dot is not.
    assert 12 <= columns <= 18, f"the focused dot is {columns} columns wide"
    assert saturation(colour) > 0.35, f"the focused dot is not the accent: {colour}"
    # A click on the focused tile minimises the app, and with no other window nothing has the focus: a 6 px muted dot.
    session.click(geometry.tile_x(0), geometry.y)
    wait_minimised(session, "alpha", True)
    session.wait_until(
        lambda: (strip := dot_strip(session, geometry)) is not None and strip[0] <= 8,
        10,
        "the minimised window's narrow dot",
    )
    columns, colour = dot_strip(session, geometry)
    session.screenshot("alpha-minimised-dot")
    assert 3 <= columns <= 8, f"the minimised window's dot is {columns} columns wide"
    assert saturation(colour) < 0.25, f"the minimised window's dot is still the accent: {colour}"
    # Brought back, the window has the focus and the accent pill again.
    session.click(geometry.tile_x(0), geometry.y)
    wait_minimised(session, "alpha", False)
    session.wait_until(
        lambda: (strip := dot_strip(session, geometry)) is not None and strip[0] >= 12,
        10,
        "the restored window's wide dot",
    )
    columns, colour = dot_strip(session, geometry)
    assert saturation(colour) > 0.35, f"the restored window's dot is not the accent: {colour}"
    session.log_report().assert_clean()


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
    assert session.capture().changed_fraction(idle, geometry.region, tolerance=6) < 0.02, (
        "the dock did not return to what it was"
    )


def test_dragging_the_first_of_three_tiles_past_the_others_puts_it_last_and_saves_the_order(start):
    session = start(preferences(pinned=("alpha", "beta", "gamma")))
    geometry = Geometry(session, 3)
    wait_dock(session, geometry)
    # The pointer ends in the last tile's slot, 32 px from its middle, so the drag passes over the second tile on its way and rests
    # on neither middle.
    drag(session, path((geometry.tile_x(0), geometry.y), (geometry.tile_x(2) + 32, geometry.y), 40))
    session.screenshot("drag-over-two")
    release(session)
    session.wait_until(lambda: saved_order(session) == ["beta", "gamma", "alpha"], 10, "the order to be saved")
    session.settled(geometry.region)
    session.screenshot("drag-over-two-settled")
    assert drawn(session, geometry, 2), "alpha's tile is not in the last slot"
    session.log_report().assert_clean()


def test_a_tile_dragged_off_the_rail_lifts_out_of_the_dock_as_an_icon_that_follows_the_pointer_and_comes_back_with_it(
    start,
):
    session = start()
    geometry = Geometry(session, 2)
    idle = wait_dock(session, geometry)
    x = geometry.tile_x(0)
    tile = geometry.tile_region(0)
    other = geometry.tile_region(1)
    # What the dock looks like with the pointer resting on the first tile (its plate lit): the drag starts there and a release
    # back over the tile ends there, so that is what the dock returns to, not the idle picture.
    session.move(x, geometry.y, settle=0.15)
    session.wait_until(
        lambda: session.capture().changed_fraction(idle, tile, tolerance=6) > 0.02, 10, "the plate to light"
    )
    resting = session.settled(geometry.region)
    # 35 px off the rail is half a lift (the lift is 0 at 18 px and 1 at 52): the tile in the dock is half gone, the icon half
    # there, and every other tile dims for the drag (0.65).
    drag(session, path((x, geometry.y), (x, geometry.y - 35), 10))
    half = session.settled(geometry.region, timeout=5)
    session.screenshot("lift-half")
    assert half.changed_fraction(idle, tile, tolerance=6) > 0.1, "the tile in the dock did not dim as it lifted"
    assert half.changed_fraction(idle, other, tolerance=6) > 0.1, "the other tile did not dim for the drag"
    # 90 px off the rail the lift is whole: the icon is under the pointer and the dock's tile is only its plate.
    session.move(x + 10, geometry.y - 90, settle=0.6)
    lifted = session.settled((x - 60, geometry.y - 150, x + 80, geometry.y - 30), timeout=5)
    session.screenshot("lift-whole")
    around = (x - 50, geometry.y - 140, x + 70, geometry.y - 40)
    assert lifted.changed_fraction(idle, around, tolerance=6) > 0.05, "no icon is under the pointer"
    assert lifted.changed_fraction(half, tile, tolerance=6) > 0.02, (
        "the tile in the dock did not go the rest of the way"
    )
    # Back over the rail the icon goes into its tile and a release there changes nothing.
    session.move(x, geometry.y, settle=0.6)
    release(session)
    back = session.settled(geometry.region)
    session.screenshot("lift-back")
    assert back.changed_fraction(resting, geometry.region, tolerance=6) < 0.02, "the dock did not return to what it was"
    assert saved_order(session) == ["alpha", "beta"]
    session.log_report().assert_clean()


# ---- the menus -----------------------------------------------------------------------------------------------------------


def changed_box(before, after, region, tolerance: int = 6):
    """The bounding box (x0, y0, x1, y1) of what differs between two screenshots inside `region`, or None."""
    x0, y0, x1, y1 = region
    difference = (
        np.abs(before.pixels[y0:y1, x0:x1, :3].astype(np.int16) - after.pixels[y0:y1, x0:x1, :3].astype(np.int16)).max(
            axis=-1
        )
        > tolerance
    )
    rows, columns = np.where(difference)
    if rows.size == 0:
        return None
    return (x0 + int(columns.min()), y0 + int(rows.min()), x0 + int(columns.max()) + 1, y0 + int(rows.max()) + 1)


def menu_area(session: Session, geometry: Geometry, bare) -> tuple[int, int, int, int]:
    """Where the menu of the dock can grow to: its own width (less the last 14 px, where a toast of the notifications plugin lies
    over its edge) from under the title bar of a window at the top left to the dock's top. A menu with a long list is taller than
    `open_menu` looks, and a notification toast shows right of it."""
    return (bare[0] - 4, 48, bare[2] - 14, int(geometry.top) - 2)


def open_menu(session: Session, geometry: Geometry, x: int, y: int, idle, rise: int = 330):
    """A right click at (x, y); the box of the card that opens above the dock, once it has stopped changing.

    The box is looked for `rise` px over the dock: the menu of a player's card is taller than the others, and a region that is
    too tall takes in the windows' title bars, whose colour changes with the focus."""
    # Beside the card the output changes too: a window's title bar goes dim when it loses the focus to the menu.
    above = (max(0, x - 260), max(0, int(geometry.top) - rise), min(session.size[2], x + 260), int(geometry.top) - 2)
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
    assert abs((box[0] + box[2]) / 2 - x) <= 3, (
        f"the card is centred on {(box[0] + box[2]) / 2}, not on the tile at {x}"
    )
    # `DockAppMenu.qml:41`: the card stands 8 px over the dock's top, which is the surface's: 8 px over the tile's top and the
    # surface's own 8 px of padding.
    assert abs(box[3] - (geometry.y - geometry.tile / 2 - 8 - 8)) <= 2, f"the card ends at {box[3]}, 8 px over the dock"
    row = lambda index: box[1] + 1 + 8 + index * 40 + 19  # noqa: E731 - 38 px rows, 2 apart, in a card inset by 8
    # "Launch new..." starts another window of the app.
    session.click(x, row(1))
    session.wait_until(lambda: len(apps_windows(session, "alpha")) == 2, 30, "a second window of alpha")
    # The menu closed with the row; a second one opens, and "Unpin from dock" unpins.
    session.settled(geometry.region)
    idle = session.settled(geometry.region)
    box = open_menu(session, geometry, x, geometry.y, idle)
    session.click(x, box[1] + 1 + 8 + 19)
    session.wait_until(
        lambda: (
            tomllib.loads((session.root / "home/.config/bingux/bingux.toml").read_text())["desktop"]["dock_apps"][
                "pinned_apps"
            ]
            == ["beta"]
        ),
        10,
        "alpha to be unpinned",
    )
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
    session.wait_until(
        lambda: changed_box(before, session.capture(), (0, 0, session.size[2], session.size[3])), 10, "the window menu"
    )
    session.settled()
    # The window menu opens upward from the button, its bottom edge at the button's: Minimise is its first row (4 rows and a
    # separator are 185 px, then 1 + 8 + 19 to the middle of the first).
    session.screenshot("window-menu-open")
    session.click(more[0] + 60, more[1] + 1 - 185 + 1 + 8 + 19)
    wait_minimised(session, "alpha", True)


def folder_preferences() -> str:
    return (
        '[desktop]\n\n[desktop.dock_apps]\npinned_apps = ["alpha", "beta", "gamma"]\n'
        'order = ["folder:t1", "gamma"]\n\n'
        '[[desktop.dock_folders]]\nid = "folder:t1"\nname = "Tools"\ncolor = "blue"\napps = ["alpha", "beta"]\n'
    )


def test_a_folder_tile_has_a_menu_whose_ungroup_row_puts_its_apps_back_in_the_dock(start):
    session = start(folder_preferences())
    geometry = Geometry(session, 2)
    idle = wait_dock(session, geometry)
    session.screenshot("folder")
    x = geometry.tile_x(0)
    session.move(x, geometry.y, settle=0.2)
    session.click(x, geometry.y, button="right", settle=0.6)
    session.wait_until(
        lambda: session.capture().changed_fraction(idle, (0, 0, session.size[2], session.size[3])) > 0.01,
        15,
        "the folder menu",
    )
    shot = session.settled()
    session.screenshot("folder-menu")
    box = changed_box(idle, shot, (0, 0, session.size[2], session.size[3]))
    assert box is not None
    rows = [
        box[1] + 1 + 8 + 19 + index * 40 for index in range(4)
    ]  # Open, Rename, Change colour, (separator: 9 px) Ungroup
    ungroup = box[1] + 1 + 8 + 3 * 40 + 9 + 2 + 19
    session.click(box[0] + 40, ungroup)
    session.wait_until(
        lambda: (
            not tomllib.loads((session.root / "home/.config/bingux/bingux.toml").read_text())["desktop"].get(
                "dock_folders"
            )
        ),
        10,
        "the folder to go",
    )
    assert rows


# ---- the folder's card ---------------------------------------------------------------------------------------------------

CELL_W, CELL_H, CARD_SIDE, CARD_HEAD, FOLDER_GAP = 86, 90, 18, 72, 8  # design/surfaces/dock.md, "The folder's card"
POPUP_DOCK_SAFE = 104  # `Theme.dockExclusiveHeight`: the 88 px dock and its padding


class FolderCard:
    """Where the open folder's card and what is in it are, from the page's formulas: centred over its tile, 8 px over the dock's
    surface or 8 px over the room the popup clamp keeps for it, whichever is higher."""

    def __init__(self, geometry: Geometry, tile: int, apps: int, pages: int = 1, options: bool = False):
        self.width = 3 * CELL_W + 2 * CARD_SIDE
        rows = 3 if pages > 1 else max(1, -(-apps // 3))
        # The options (nine swatches and the Ungroup button) add 92 px under the grid; the card stays over the dock, so it grows up.
        self.height = CARD_HEAD + rows * CELL_H + FOLDER_GAP + (36 if pages > 1 else 16) + (92 if options else 0)
        self.left = round(geometry.tile_x(tile) - self.width / 2)
        # The popup's default clamp (`ShellPopup.qml:53`) keeps `Theme.dockExclusiveHeight` (104) and the gap under the card, which is
        # 8 px further up than the dock's own top for a dock of the default size.
        self.bottom = round(min(geometry.top - FOLDER_GAP, geometry.height - POPUP_DOCK_SAFE - FOLDER_GAP))
        self.top = self.bottom - self.height

    @property
    def region(self) -> tuple[int, int, int, int]:
        return (self.left - 4, self.top - 4, self.left + self.width + 4, self.bottom + 4)

    def cell(self, index: int) -> tuple[int, int]:
        """The middle of the app at `index` of the first page."""
        return (
            self.left + CARD_SIDE + (index % 3) * CELL_W + CELL_W // 2,
            self.top + CARD_HEAD + (index // 3) * CELL_H + CELL_H // 2,
        )

    @property
    def name(self) -> tuple[int, int]:
        return (self.left + CARD_SIDE + 60, self.top + 14 + 18)

    @property
    def options_button(self) -> tuple[int, int]:
        return (self.left + self.width - CARD_SIDE - 18, self.top + 14 + 18)


def saved_folders(session: Session) -> list[dict]:
    text = (session.root / "home" / ".config" / "bingux" / "bingux.toml").read_text()
    return tomllib.loads(text)["desktop"].get("dock_folders", [])


def three_app_folder() -> str:
    return (
        '[desktop]\n\n[desktop.dock_apps]\npinned_apps = ["alpha", "beta", "gamma", "delta"]\n'
        'order = ["folder:t1", "delta"]\n\n'
        '[[desktop.dock_folders]]\nid = "folder:t1"\nname = "Tools"\ncolor = "blue"\napps = ["alpha", "beta", "gamma"]\n'
    )


FOUR_APPS = ("alpha", "beta", "gamma", "delta")


def open_folder_card(session: Session, geometry: Geometry, card: FolderCard, idle, tile: int = 0):
    """A left click on the folder's tile; the screenshot of the card once it is up and has stopped changing."""
    session.click(geometry.tile_x(tile), geometry.y, settle=0.3)
    try:
        # What is seen of the card is its outline, its text and its icons: on the GPU renderer the card's fill is the blur of the
        # black stage behind it, so the fraction of pixels that changed says nothing, and the box of the rows that did does.
        session.wait_until(
            lambda: changed_box(idle, session.capture(), card.region) is not None, 15, "the folder's card"
        )
    except TimeoutError:
        session.screenshot("folder-card-not-open")
        raise
    return session.settled(card.region)


def test_a_click_on_a_folder_tile_opens_its_card_over_it_and_a_click_on_an_app_starts_it(start):
    session = start(three_app_folder(), apps=FOUR_APPS)
    geometry = Geometry(session, 2)
    idle = wait_dock(session, geometry)
    card = FolderCard(geometry, 0, 3)
    shot = open_folder_card(session, geometry, card, idle)
    session.screenshot("folder-card")
    box = changed_box(idle, shot, card.region)
    assert box is not None
    assert abs((box[0] + box[2]) / 2 - geometry.tile_x(0)) <= 3, f"the card is centred on {(box[0] + box[2]) / 2}"
    assert abs(box[2] - box[0] - card.width) <= 4, f"the card is {box[2] - box[0]} px wide, not {card.width}"
    assert abs(box[3] - card.bottom) <= 4, f"the card ends at {box[3]}, 8 px over the dock at {card.bottom}"
    assert abs(box[1] - card.top) <= 4, f"the card starts at {box[1]}, not {card.top}"
    # An app of the card: a click starts it (it has no window) and the card goes.
    session.click(*card.cell(1), settle=0.3)
    session.wait_until(lambda: apps_windows(session, "beta"), 30, "beta's window")
    # The card's place is under beta's window for part of it, and where the compositor puts a new window varies: only what the
    # window does not cover is compared with the empty stage. Below the window's foot is the part the card is the only thing in; when
    # the window comes down too far for that, the largest band of the card's place the window leaves (above, left or right of it).
    properties = window_properties(session, "beta")
    left, top = int(properties["x"]), int(properties["y"])
    right, foot = left + int(properties["width"]), top + int(properties["height"])
    place = (card.left + 10, card.top + 10, card.left + card.width - 10, card.bottom - 10)
    bands = [
        (place[0], max(place[1], foot + 8), place[2], place[3]),
        (place[0], place[1], place[2], min(place[3], top - 8)),
        (place[0], place[1], min(place[2], left - 8), place[3]),
        (max(place[0], right + 8), place[1], place[2], place[3]),
    ]

    def room(band: tuple[int, int, int, int]) -> int:
        return max(0, band[2] - band[0]) * max(0, band[3] - band[1])

    below = bands[0] if bands[0][3] - bands[0][1] > 40 else max(bands, key=room)
    assert below[3] - below[1] > 40 and below[2] - below[0] > 40, (
        f"the window ({left}, {top}, {right}, {foot}) leaves too little of the card's place to look at: {below}"
    )
    try:
        session.wait_until(
            lambda: session.capture().changed_fraction(idle, below, tolerance=6) < 0.02, 15, "the card to close"
        )
    except TimeoutError:
        session.screenshot("folder-card-stayed")
        raise
    session.log_report().assert_clean()


def test_an_app_dragged_out_of_the_folder_card_leaves_the_folder_and_one_dragged_inside_it_takes_a_new_place(start):
    session = start(three_app_folder(), apps=FOUR_APPS)
    geometry = Geometry(session, 2)
    idle = wait_dock(session, geometry)
    card = FolderCard(geometry, 0, 3)
    open_folder_card(session, geometry, card, idle)
    # Inside the card: the first app onto the third's cell makes it the last.
    drag(session, path(card.cell(0), card.cell(2), 12))
    session.screenshot("member-drag-inside")
    release(session)
    session.wait_until(
        lambda: saved_folders(session)[0]["apps"] == ["beta", "gamma", "alpha"], 10, "the folder's order"
    )
    # Outside it, far over the dock's reach: the app goes, and the folder keeps the other two.
    session.settled(card.region)
    pointer = (card.cell(0)[0], card.top - 120)
    drag(session, path(card.cell(0), pointer, 20))
    shot = session.settled((pointer[0] - 80, pointer[1] - 80, pointer[0] + 80, pointer[1] + 80))
    session.screenshot("member-drag-outside")
    # `DockFolderPopup.qml:281-293`: the icon is on the whole output's layer, centred on the pointer (`x: memberDragX - width / 2`),
    # so it is drawn here, 120 px over the card, where the card's own surface does not reach.
    around = (pointer[0] - 80, pointer[1] - 80, pointer[0] + 80, pointer[1] + 80)
    box = changed_box(idle, shot, around)
    assert box is not None, "no icon follows the pointer out of the card"
    assert abs((box[0] + box[2]) / 2 - pointer[0]) <= 6 and abs((box[1] + box[3]) / 2 - pointer[1]) <= 6, (
        f"the icon is at {box}, not centred on the pointer {pointer}"
    )
    release(session)
    session.wait_until(
        lambda: saved_folders(session)[0]["apps"] == ["gamma", "alpha"], 10, "the app to leave the folder"
    )
    session.log_report().assert_clean()


def test_the_name_of_the_folder_is_renamed_in_its_card_and_escape_closes_the_card(start):
    session = start(three_app_folder(), apps=FOUR_APPS)
    geometry = Geometry(session, 2)
    idle = wait_dock(session, geometry)
    card = FolderCard(geometry, 0, 3)
    open_folder_card(session, geometry, card, idle)
    session.click(*card.name, settle=0.4)
    session.screenshot("folder-rename")
    # The field starts with its text selected (`DockFolderPopup.qml:329`), so typing replaces the name.
    session.type("Work")
    session.key("Return")
    session.wait_until(lambda: saved_folders(session)[0]["name"] == "Work", 10, "the new name")
    session.key("Escape")
    session.wait_until(
        lambda: session.capture().changed_fraction(idle, card.region, tolerance=6) < 0.02, 15, "the card to close"
    )


def test_the_options_of_the_card_recolour_the_folder_and_ungroup_puts_its_apps_back(start):
    session = start(three_app_folder(), apps=FOUR_APPS)
    geometry = Geometry(session, 2)
    idle = wait_dock(session, geometry)
    card = FolderCard(geometry, 0, 3)
    open_folder_card(session, geometry, card, idle)
    session.click(*card.options_button, settle=0.5)
    opened = FolderCard(geometry, 0, 3, options=True)
    session.settled(opened.region)
    session.screenshot("folder-options")
    footer = 72 + 1 * 90 + 8  # the options start under the grid's one row
    swatch = (opened.left + CARD_SIDE + 2 * 28 + 11, opened.top + footer + 8 + 11)
    session.click(*swatch, settle=0.3)
    session.wait_until(lambda: saved_folders(session)[0]["color"] == "green", 10, "the folder's colour")
    session.click(opened.left + CARD_SIDE + 40, opened.top + footer + 8 + 36 + 17, settle=0.3)
    session.wait_until(lambda: not saved_folders(session), 10, "the folder to be ungrouped")
    session.log_report().assert_clean()


# ---- notifications and players in the app menu ----------------------------------------------------------------------------

BADGE_RED = np.array([0xE5, 0x2F, 0x3C])


def badge_pixels(shot, geometry: Geometry, index: int = 0) -> int:
    """How many pixels of the tile's top right quarter are the notification badge's red."""
    x, y = geometry.tile_x(index), geometry.y
    patch = shot.pixels[y - geometry.tile // 2 : y, x : x + geometry.tile // 2, :3].astype(int)
    return int((np.abs(patch - BADGE_RED).max(axis=-1) <= 8).sum())


def test_a_notification_of_an_app_badges_its_tile_and_has_a_card_in_its_menu(start):
    session = start(notifications=True)
    geometry = Geometry(session, 2)
    launch(session, "alpha")
    session.wait_until(lambda: drawn(session, geometry, 0), 20, "the dock")
    idle = session.settled(geometry.region)
    assert badge_pixels(idle, geometry) == 0
    notify(session, "Lunch at one", "Bring the notes.", "Alpha", "alpha")
    try:
        session.wait_until(lambda: badge_pixels(session.capture(), geometry) > 50, 20, "the badge on alpha's tile")
    except TimeoutError:
        session.screenshot("no-badge")
        raise
    session.screenshot("badge")
    assert badge_pixels(session.capture(), geometry, 1) == 0, "beta's tile has a badge"
    # The menu is the wider one, and its first card is the notification.
    badged = session.settled(geometry.region)
    box = open_menu(session, geometry, geometry.tile_x(0), geometry.y, badged)
    session.screenshot("app-menu-with-card")
    width = box[2] - box[0]
    assert 316 <= width <= 330, f"the card is {width} px wide, not 320 (and its outline)"
    session.log_report().assert_clean()


def card_height(with_card, without_card) -> int:
    """How tall a card of the app menu is, from the two boxes of the menu with it and without it: the card, a 2 px gap, the 8 px
    separator and a 2 px gap."""
    return (with_card[3] - with_card[1]) - (without_card[3] - without_card[1]) - 12


def close_menu(session: Session, geometry: Geometry, idle, app: str = "alpha") -> None:
    """A press on the empty stage, which closes a menu (`ShellPopup.qml`: an outside click), and the menu has gone from the screen.
    A window of `app` is shown at the top left, so only what is under the window's foot is looked at: the menu's lower part. (Escape
    does not reach the app menu in this session: the menu does not take the keyboard from the window, which is a finding in the
    report, not something to hide here.)"""
    session.click(150, 600, settle=0.3)
    properties = window_properties(session, app)
    foot = int(properties["y"]) + int(properties["height"]) + 8 if properties else 0
    above = (0, foot, session.size[2], int(geometry.top) - 2)
    session.wait_until(
        lambda: session.capture().changed_fraction(idle, above, tolerance=6) < 0.002, 15, "the menu to close"
    )


@pytest.mark.parametrize("notifications_first", [False, True], ids=["dock-first", "notifications-first"])
def test_the_badge_comes_whichever_of_the_dock_and_the_notifications_plugin_starts_first(start, notifications_first):
    """The dock asks the notifications plugin for its senders when it starts and again on each event it emits; the plugin emits
    one more right after it registers the export (`design/shell.md`, "Notifications"), so either order ends in a badge."""
    session = start(notifications=True, notifications_first=notifications_first)
    geometry = Geometry(session, 2)
    launch(session, "alpha")
    session.wait_until(lambda: drawn(session, geometry, 0), 20, "the dock")
    notify(session, "Lunch at one", "Bring the notes.", "Alpha", "alpha")
    session.wait_until(lambda: badge_pixels(session.capture(), geometry) > 50, 20, "the badge on alpha's tile")
    session.log_report().assert_clean()


def test_the_close_button_of_a_notification_card_dismisses_it_and_the_menu_follows_and_the_badge_goes(start):
    session = start(notifications=True)
    geometry = Geometry(session, 2)
    launch(session, "alpha")
    session.wait_until(lambda: drawn(session, geometry, 0), 20, "the dock")
    idle = session.settled(geometry.region)
    x = geometry.tile_x(0)
    bare = open_menu(session, geometry, x, geometry.y, idle)
    close_menu(session, geometry, idle)
    notify(session, "Lunch at one", "Bring the notes.", "Alpha", "alpha")
    session.wait_until(lambda: badge_pixels(session.capture(), geometry) > 50, 20, "the badge on alpha's tile")
    badged = session.settled(geometry.region)
    box = open_menu(session, geometry, x, geometry.y, badged)
    height = card_height(box, bare)
    assert 80 <= height <= 140, f"the card is {height} px tall"
    left, top = box[0] + 1 + 8, box[1] + 1 + 8
    # The close button shows while the pointer is on the card: 16 px of padding and the 32 px control's middle in from the right,
    # 16 px of padding and the middle of the 32 px header down.
    session.move(left + 100, top + 40, settle=0.4)
    session.screenshot("card-hovered")
    session.click(left + 304 - 32, top + 32, settle=0.5)
    session.screenshot("card-dismissed")
    try:
        session.wait_until(lambda: badge_pixels(session.capture(), geometry) == 0, 20, "the badge to go")
    except TimeoutError:
        session.screenshot("badge-stayed")
        raise
    # The menu is as short as one without the card (it follows over 240 ms).
    session.wait_until(
        lambda: card_height(changed_box(idle, session.capture(), menu_area(session, geometry, bare)) or bare, bare) <= -8,
        20,
        "the menu to shrink to its rows",
    )  # fmt: skip
    session.log_report().assert_clean()


def test_an_action_button_of_a_notification_card_invokes_the_action_and_the_card_stays(start):
    session = start(notifications=True)
    geometry = Geometry(session, 2)
    launch(session, "alpha")
    session.wait_until(lambda: drawn(session, geometry, 0), 20, "the dock")
    idle = session.settled(geometry.region)
    x = geometry.tile_x(0)
    bare = open_menu(session, geometry, x, geometry.y, idle)
    close_menu(session, geometry, idle)
    monitor = session.spawn(["gdbus", "monitor", "--session", "--dest", NOTIFICATIONS], name="notification-monitor")
    # A resident notification stays after an action: the card is not taken away by the dock, only by what the sender and the
    # notification service do (`Model::closed`: an action closes one that is not resident).
    notify(session, "Re: lunch", "Bring the notes.", "Alpha", "alpha", actions=("reply", "Reply"), resident=True)
    session.wait_until(lambda: badge_pixels(session.capture(), geometry) > 50, 20, "the badge on alpha's tile")
    badged = session.settled(geometry.region)
    box = open_menu(session, geometry, x, geometry.y, badged)
    height = card_height(box, bare)
    left, top = box[0] + 1 + 8, box[1] + 1 + 8
    # "Reply" is the one button, in the column right of the 32 px icon, 16 px up from the card's foot and 18 px of its 36.
    reply = (left + 16 + 32 + 8 + 20, top + height - 16 - 18)
    session.move(*reply, settle=0.4)
    session.screenshot("card-button-hovered")
    session.click(*reply, settle=0.5)
    try:
        session.wait_until(
            lambda: "ActionInvoked" in monitor.log.read_text() and "reply" in monitor.log.read_text(), 10, "the action"
        )
    except TimeoutError:
        session.screenshot("no-action")
        raise
    assert badge_pixels(session.capture(), geometry) > 50, "an action took the notification away"
    session.log_report().assert_clean()


def test_a_card_that_comes_while_the_menu_is_open_is_added_to_it_and_five_notifications_make_a_list_that_stops_at_320(
    start,
):
    session = start(notifications=True)
    geometry = Geometry(session, 2)
    launch(session, "alpha")
    session.wait_until(lambda: drawn(session, geometry, 0), 20, "the dock")
    idle = session.settled(geometry.region)
    x = geometry.tile_x(0)
    bare = open_menu(session, geometry, x, geometry.y, idle)
    above = menu_area(session, geometry, bare)
    # A notification comes while it is open: the menu is taller by its card (the menu rebuilt is not what the QML does: it grows).
    notify(
        session,
        "Lunch 0",
        "Bring the notes, the long agenda and the numbers from the last quarter's report.",
        "Alpha",
        "alpha",
    )
    session.wait_until(
        lambda: (box := changed_box(idle, session.capture(), above)) is not None and card_height(box, bare) > 60,
        20,
        "the menu to take the card",
    )
    one = session.settled(above)
    one_box = changed_box(idle, one, above)
    assert one_box is not None
    session.screenshot("one-card-while-open")
    for number in range(1, 5):
        notify(
            session,
            f"Lunch {number}",
            "Bring the notes, the long agenda and the numbers from the last quarter's report.",
            "Alpha",
            "alpha",
        )
    # Five cards are over 320 px: the list is 320 tall, the card 12 px of gaps and a separator under it.
    session.wait_until(
        lambda: (box := changed_box(idle, session.capture(), above)) is not None and abs(card_height(box, bare) - 320) <= 3,
        20,
        "the list to stop at 320 px",
    )  # fmt: skip
    full = session.settled(above)
    box = changed_box(idle, full, above)
    assert box is not None
    session.screenshot("five-cards")
    assert abs(card_height(box, bare) - 320) <= 3, f"the list is {card_height(box, bare)} px, not 320"
    # The wheel over the list takes the cards up; the menu keeps its size.
    left, top = box[0] + 1 + 8, box[1] + 1 + 8
    list_box = (left, top, left + 304, top + 320)
    session.move(left + 100, top + 100, settle=0.3)
    session.scroll(400, settle=0.8)
    scrolled = session.settled(above)
    session.screenshot("five-cards-scrolled")
    assert scrolled.changed_fraction(full, list_box, tolerance=6) > 0.05, "the wheel did not move the list"
    after = changed_box(idle, scrolled, above)
    assert after is not None and abs((after[3] - after[1]) - (box[3] - box[1])) <= 3, (
        "the menu changed size with the wheel"
    )
    session.log_report().assert_clean()


# Inside a player's card (`MediaControls.qml`): the seek bar starts under 12 px of padding, the 64 px art row and a gap, and the middle
# of the 40 px transport row is a 36 px bar and two gaps further down.
SEEK_TOP = 12 + 64 + 8
PLAY_ROW = SEEK_TOP + 36 + 8 + 20
# The menu of an app with a player is the player's card (180 px) and the rows, 357 px over the dock
PLAYER_RISE = 420


def start_player(session: Session, name: str, entry: str, length: int = 240) -> Path:
    """A fake player that plays nothing (`bxdesktop/mpris.py`); the file it writes the calls it hears in."""
    source = Path(__file__).resolve().parent.parent / "bxdesktop" / "mpris.py"
    target = session.root / "tmp" / "bin" / "mpris.py"
    target.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy(source, target)
    log = session.root / "tmp" / "mpris.log"
    log.write_text("")
    session.spawn(["python3", "/tmp/bin/mpris.py", name, entry, "A song", str(length), "/tmp/mpris.log"], name="mpris")
    session.wait_until(
        lambda: name in session.run(["busctl", "--user", "list", "--no-pager"], check=False).stdout,
        20,
        "the player on the bus",
    )
    return log


def test_the_app_menu_of_a_playing_app_has_its_players_card_and_the_buttons_control_the_player(start):
    session = start()
    geometry = Geometry(session, 2)
    launch(session, "alpha")
    session.wait_until(lambda: drawn(session, geometry, 0), 20, "the dock")
    log = start_player(session, "alpha", "alpha")
    idle = session.settled(geometry.region)
    x = geometry.tile_x(0)
    box = open_menu(session, geometry, x, geometry.y, idle, rise=PLAYER_RISE)
    session.screenshot("app-menu-with-player")
    width = box[2] - box[0]
    assert 316 <= width <= 330, f"the card is {width} px wide, not 320 (and its outline)"
    # The player's card is the first in the menu: 304 px wide inside the card's 8 px and its outline, 180 high. Its rows are the QML's
    # (`MediaControls.qml:104,349,638`, `Theme.qml:171-174`): 12 px of padding, the 64 px art row, the 36 px seek bar and the
    # 40 px transport row, 8 px apart; the play button is the middle of the three, so the card's middle across, 128 + 20 down
    # (the reference capture of the card, flat, has its disc at 40 px across with its middle 148 px under the card's top).
    card_left, card_top = box[0] + 1 + 8, box[1] + 1 + 8
    play = (card_left + 152, card_top + PLAY_ROW)
    session.click(*play, settle=0.4)
    session.wait_until(lambda: "Play" in log.read_text().split(), 10, "the player to be asked to play")
    # The menu stays open and the button now says pause: a second press pauses.
    session.click(*play, settle=0.6)
    session.wait_until(lambda: "Pause" in log.read_text().split(), 10, "the player to be asked to pause")
    session.screenshot("app-menu-player-paused")
    session.log_report().assert_clean()


def test_the_playhead_of_a_playing_card_moves_and_the_seek_bar_asks_the_player_to_go_there(start):
    session = start()
    geometry = Geometry(session, 2)
    launch(session, "alpha")
    session.wait_until(lambda: drawn(session, geometry, 0), 20, "the dock")
    log = start_player(session, "alpha", "alpha", length=20)
    idle = session.settled(geometry.region)
    x = geometry.tile_x(0)
    box = open_menu(session, geometry, x, geometry.y, idle, rise=PLAYER_RISE)
    card_left, card_top = box[0] + 1 + 8, box[1] + 1 + 8
    play = (card_left + 152, card_top + PLAY_ROW)
    seek_row = (card_left + 12, card_top + SEEK_TOP, card_left + 304 - 12, card_top + SEEK_TOP + 36)
    session.click(*play, settle=0.4)
    session.wait_until(lambda: "Play" in log.read_text().split(), 10, "the player to play")
    # Playing: the bar fills and the time moves with the clock, with nothing else said to the player.
    # The bar moves every frame, so there is no quiet moment to wait for: one frame now and one three seconds on.
    started = session.capture()
    time.sleep(3.0)
    later = session.capture()
    session.screenshot("playhead-3s")
    assert later.changed_fraction(started, seek_row, tolerance=6) > 0.004, "the playhead did not move in three seconds"
    # A press on the middle of the bar asks the player for about half the track (the middle of its 20 s).
    session.click(card_left + 152, card_top + SEEK_TOP + 18, settle=0.6)
    session.wait_until(
        lambda: any(line.startswith(("SetPosition", "Seek")) for line in log.read_text().splitlines()), 10, "the seek"
    )
    heard = [line for line in log.read_text().splitlines() if line.startswith(("SetPosition", "Seek"))][-1]
    assert heard.startswith("SetPosition"), heard
    seconds = float(heard.split()[1])
    assert 6.0 <= seconds <= 14.0, f"the bar's middle asked for {seconds} s of 20"
    session.log_report().assert_clean()


def test_the_next_and_previous_buttons_of_a_card_ask_the_player_for_the_next_and_previous_track(start):
    session = start()
    geometry = Geometry(session, 2)
    launch(session, "alpha")
    session.wait_until(lambda: drawn(session, geometry, 0), 20, "the dock")
    log = start_player(session, "alpha", "alpha")
    idle = session.settled(geometry.region)
    box = open_menu(session, geometry, geometry.tile_x(0), geometry.y, idle, rise=PLAYER_RISE)
    card_left, card_top = box[0] + 1 + 8, box[1] + 1 + 8
    # The three 40 px buttons sit 8 px apart in the transport row, the middle one ("play") in the card's middle.
    row = card_top + PLAY_ROW
    previous = card_left + 152 - 48
    following = card_left + 152 + 48
    session.click(following, row, settle=0.4)
    session.wait_until(lambda: "Next" in log.read_text().split(), 10, "the next track")
    session.click(previous, row, settle=0.4)
    session.wait_until(lambda: "Previous" in log.read_text().split(), 10, "the previous track")
    session.log_report().assert_clean()


# ---- the window menu's workspaces ------------------------------------------------------------------------------------------


def workspace_block() -> Block:
    """Gnoblin's bundled workspace switcher with two workspaces, so a window has another to go to."""
    return Block(
        "workspace-switcher",
        children=(
            Block('workspace "one"', (("name", "One"),)),
            Block('workspace "two"', (("name", "Two"),)),
        ),
    )


def test_the_window_menu_offers_to_move_a_window_to_the_other_workspace(start):
    session = start(blocks=(workspace_block(),))
    geometry = Geometry(session, 2)
    launch(session, "alpha")
    session.wait_until(lambda: drawn(session, geometry, 0), 20, "the dock")
    session.wait_until(
        lambda: len(session._gnoblin_json("workspace", "list").get("objects", [])) >= 2, 20, "two workspaces"
    )
    idle = session.settled(geometry.region)
    x = geometry.tile_x(0)
    box = open_menu(session, geometry, x, geometry.y, idle)
    window_row = box[1] + 1 + 8 + 38 + 2 + 38 + 2 + 8 + 2 + 21 + 2 + 19
    more = (box[2] - 1 - 8 - 4 - 28 - 8 - 14, window_row)
    before = session.capture()
    session.click(*more)
    session.wait_until(
        lambda: changed_box(before, session.capture(), (0, 0, session.size[2], session.size[3])), 10, "the window menu"
    )
    session.settled()
    session.screenshot("window-menu-workspaces")
    # Minimise, Maximise, Fullscreen, a separator, "Move to ...", a separator and Close: the move row is the fifth.
    # The window's properties do not name its workspace (`gnoblinctl` publishes none), so a window that went to the other,
    # inactive workspace is seen as a person sees it: it is no longer on the screen.
    assert is_shown(session, "alpha")
    session.click(more[0] + 60, more[1] + 1 - 232 + 1 + 8 + 3 * 40 + 9 + 2 + 19)
    wait_minimised(session, "alpha", True)


# ---- the output and the keyboard ---------------------------------------------------------------------------------------------


def test_the_dock_follows_an_output_that_changes_size_after_it_attached(start):
    session = start()
    first = Geometry(session, 2)
    wait_dock(session, first)
    output = session._objects("output")[0]["id"]
    session.gnoblinctl("output", "call", str(output), "apply", "mode=1920x1080@60.000", "scale=1")
    session.relayout()
    assert session.size[2:] == (1920, 1080), session.size
    # The dock is in the middle of the bottom edge of the output as it now is (`Dock.qml`: centred on the output's width).
    geometry = Geometry(session, 2)
    session.wait_until(lambda: drawn(session, geometry, 0), 20, "the dock at the middle of the new output")
    shot = wait_dock(session, geometry)
    session.screenshot("dock-after-mode-change")
    middle = shot.pixels[geometry.y, :, :3].astype(int)
    columns = np.where(np.abs(middle - middle[4]).max(axis=1) > 6)[0]
    assert columns.size and abs(columns.min() - geometry.left) <= 3, (
        f"the dock starts at {columns.min() if columns.size else None}, not {geometry.left}"
    )
    # A click on a tile lands on that tile: alpha has no window, so the click starts it.
    session.click(geometry.tile_x(0), geometry.y, settle=0.3)
    session.wait_until(lambda: apps_windows(session, "alpha"), 30, "alpha's window")


def test_the_app_menu_opens_again_after_its_window_menu_was_closed_with_escape(start):
    session = start()
    geometry = Geometry(session, 2)
    launch(session, "alpha")
    session.wait_until(lambda: drawn(session, geometry, 0), 20, "the dock")
    idle = session.settled(geometry.region)
    x = geometry.tile_x(0)
    box = open_menu(session, geometry, x, geometry.y, idle)
    window_row = box[1] + 1 + 8 + 38 + 2 + 38 + 2 + 8 + 2 + 21 + 2 + 19
    before = session.capture()
    session.click(box[2] - 1 - 8 - 4 - 28 - 8 - 14, window_row)
    session.wait_until(
        lambda: changed_box(before, session.capture(), (0, 0, session.size[2], session.size[3])), 10, "the window menu"
    )
    session.settled()
    # The first Escape closes the window menu, the second has no menu left to close.
    session.key("Escape")
    time.sleep(1.5)
    session.key("Escape")
    time.sleep(1.5)
    idle = session.settled(geometry.region)
    box = open_menu(session, geometry, x, geometry.y, idle)
    session.screenshot("app-menu-again")
    assert box[3] - box[1] > 100, f"the card is {box[3] - box[1]} px tall: it did not open whole"
    session.log_report().assert_clean()


def test_escape_closes_the_app_menu_as_the_qml_does(start):
    session = start()
    geometry = Geometry(session, 2)
    launch(session, "alpha")
    session.wait_until(lambda: drawn(session, geometry, 0), 20, "the dock")
    idle = session.settled(geometry.region)
    open_menu(session, geometry, geometry.tile_x(0), geometry.y, idle)
    session.key("Escape")
    properties = window_properties(session, "alpha")
    foot = int(properties["y"]) + int(properties["height"]) + 8
    below = (0, foot, session.size[2], int(geometry.top) - 2)
    session.wait_until(
        lambda: session.capture().changed_fraction(idle, below, tolerance=6) < 0.002, 15, "Escape to close the menu"
    )


# ---- the desktop's colour scheme and accent ------------------------------------------------------------------------------

INTERFACE = "org.gnome.desktop.interface"


def gsettings(session: Session, key: str, value: str) -> None:
    session.run(["gsettings", "set", INTERFACE, key, value])


def accent_of(shot, box) -> tuple[int, int, int] | None:
    """The mean colour of the strongly coloured pixels of `box` (the tiles and the cards are grey), or None when it has none."""
    x0, y0, x1, y1 = box
    pixels = shot.pixels[y0:y1, x0:x1, :3].astype(int)
    coloured = (pixels.max(axis=2) - pixels.min(axis=2)) > 60
    if int(coloured.sum()) < 6:
        return None
    mean = pixels[coloured].mean(axis=0)
    return int(mean[0]), int(mean[1]), int(mean[2])


def hue_of(colour: tuple[int, int, int] | None) -> str | None:
    return None if colour is None else ("red", "green", "blue")[max(range(3), key=lambda channel: colour[channel])]


def test_the_dock_and_its_menu_follow_the_desktops_accent_and_scheme_with_no_restart(start):
    """`Theme.qml` follows `accent-color` and `color-scheme` live. The focused window's dot under a tile is the accent, and so is the
    label of the active window's row in the app menu: both change with the settings while the dock runs and while the menu is open,
    and the dock draws no appearance of its own from the start."""
    session = start()
    geometry = Geometry(session, 2)
    launch(session, "alpha")
    session.wait_until(lambda: drawn(session, geometry, 0), 20, "the dock")
    x = geometry.tile_x(0)
    # The dot of alpha's focused window: 16 by 6, in the lowest 10 px of the tile's column, under the icon.
    dots = (x - 12, session.size[3] - 22, x + 12, session.size[3] - 12)
    gsettings(session, "color-scheme", "'default'")
    gsettings(session, "accent-color", "'blue'")
    session.wait_until(
        lambda: hue_of(accent_of(session.capture(), dots)) == "blue", 30, "the dot to be the default scheme's blue"
    )
    default_blue = accent_of(session.capture(), dots)
    assert default_blue is not None
    gsettings(session, "color-scheme", "'prefer-dark'")
    session.wait_until(
        lambda: (got := accent_of(session.capture(), dots)) is not None and sum(got) > sum(default_blue) + 40,
        30,
        "the dot to turn the dark scheme's lighter blue",
    )
    session.screenshot("dark-blue")
    gsettings(session, "accent-color", "'green'")
    session.wait_until(lambda: hue_of(accent_of(session.capture(), dots)) == "green", 30, "the dot to turn green")
    # A menu that opens now is drawn in green; one that is open when the accent changes follows too. (The open menu has the keyboard,
    # so the window is not the focused one and its dot is muted: the dock is read before.)
    idle = session.settled(geometry.region)
    box = open_menu(session, geometry, x, geometry.y, idle)
    session.wait_until(
        lambda: hue_of(accent_of(session.capture(), box)) == "green", 30, "the app menu's active window to be green"
    )
    session.screenshot("menu-green")
    gsettings(session, "accent-color", "'red'")
    session.wait_until(lambda: hue_of(accent_of(session.capture(), box)) == "red", 30, "the open menu to turn red")
    session.screenshot("menu-red")
    session.log_report().assert_clean()


# ---- Steam games ---------------------------------------------------------------------------------------------------------------


def steam_manifest(app_id: str, name: str) -> str:
    return f'"AppState"\n{{\n\t"appid"\t\t"{app_id}"\n\t"name"\t\t"{name}"\n}}\n'


def test_a_steam_games_window_is_a_tile_named_for_the_game_and_its_click_runs_the_launcher(start):
    """`steam-games.py` and `SteamApplications.js`: a window whose app id is `steam_app_<id>` belongs to the installed game with that id,
    which the dock reads from the Steam library (placeholder ids and names here) with no desktop entry for it. The tile is the game's,
    and a middle click on it (a new window, `desktop.dock_middle_click`) asks the launcher for `steam_app_<id>`, as the QML did."""
    library = ".local/share/Steam/steamapps"
    session = start(
        extra_files={
            f"{library}/appmanifest_1000002.acf": steam_manifest("1000002", "Example Game Two"),
            f"{library}/appmanifest_1000003.acf": steam_manifest("1000003", "Example Game Three"),
        }
    )
    wait_dock(session, Geometry(session, 2))
    game = session.launch(
        ["foot", "-a", "steam_app_1000002", "-T", "Example Game Two", "sleep", "600"], title="Example Game Two"
    )
    geometry = Geometry(session, 3, pinned=2)

    def listed() -> dict | None:
        text = session.gnoblinctl("plugin", "call", "dock::list")
        apps = json.loads(text[text.index("{") : text.rindex("}") + 1])["apps"]
        return next((app for app in apps if app["id"] == "steam_app_1000002"), None)

    found = session.wait_until(listed, 30, "the game's tile")
    assert found["name"] == "Example Game Two", found
    assert found["windows"] == 1 and found["pinned"] is False, found
    session.wait_until(lambda: drawn(session, geometry, 2), 30, "the game's tile to be drawn")
    session.screenshot("steam-game-tile")
    # A middle click starts the game again: the launcher is asked for the game by its id.
    session.move(geometry.tile_x(2), geometry.y, settle=0.3)
    press(session, "middle")
    release(session, "middle")

    def asked() -> bool:
        calls = session.root / "tmp" / "launches"
        return calls.exists() and any("steam_app_1000002" in line for line in calls.read_text().splitlines())

    session.wait_until(asked, 30, "the launcher to be asked for the game")
    assert game is not None
    session.log_report().assert_clean()


# ---- an application the session bus starts ------------------------------------------------------------------------------------

FAKE_ID = "dev.bingux.FakeActivatable"
TOKEN = "dock-activation-test-token"

# An application that is D-Bus activatable, like a file manager: the bus starts it when a message goes to its name, it takes
# `STARTUP` seconds to be ready (a real one loads its libraries and settings), and it opens a window only when it is told to,
# by `Activate` or by the `new-window` action. Told nothing, it ends when GApplication's wait for a first message is over (10 s).
# What it was told is in its log, with the platform data that came with the message.
FAKE_APP = """#!/usr/bin/python3
import json
import os
import subprocess
import sys
import time

import gi

gi.require_version("Gio", "2.0")
from gi.repository import Gio

APP_ID = "dev.bingux.FakeActivatable"
STARTUP = 2.0


def note(**row):
    with open("/tmp/fake-activatable.log", "a") as log:
        log.write(json.dumps(row) + "\\n")


class Application(Gio.Application):
    def __init__(self):
        super().__init__(application_id=APP_ID, flags=Gio.ApplicationFlags.IS_SERVICE)
        self.told = {}
        action = Gio.SimpleAction.new("new-window", None)
        action.connect("activate", lambda *_: self.open("new-window"))
        self.add_action(action)

    def do_before_emit(self, platform_data):
        self.told = platform_data.unpack()

    def open(self, title):
        note(event=title, platform=self.told)
        env = dict(os.environ)
        env.pop("XDG_ACTIVATION_TOKEN", None)
        if self.told.get("activation-token"):
            env["XDG_ACTIVATION_TOKEN"] = self.told["activation-token"]
        subprocess.Popen(["foot", "-a", APP_ID, "-T", title, "sleep", "600"], env=env, start_new_session=True)
        self.hold()

    def do_activate(self):
        self.open("activate")


note(event="started")
time.sleep(STARTUP)
status = Application().run(sys.argv)
note(event="ended", status=status)
"""

FAKE_SERVICE = f"[D-BUS Service]\nName={FAKE_ID}\nExec=/tmp/bin/fake-activatable\n"

FAKE_ENTRY = (
    "[Desktop Entry]\nType=Application\nName=Fake Files\nIcon=utilities-terminal\nStartupNotify=true\n"
    "DBusActivatable=true\nExec=/tmp/bin/fake-activatable\nActions=new-window;\n"
    "[Desktop Action new-window]\nName=New Window\nExec=/tmp/bin/fake-activatable --new-window\n"
)

# The real launch helper, with what it says kept in a file as well: the dock shows a launch failure as a notification, which a
# session with no notification service drops, and a test that sees no window needs the reason.
LAUNCH_HELPER = """#!/bin/sh
out=$({helper} launch-application "$@" 2>&1)
code=$?
printf '%s\\n' "$out" >>/tmp/launch-helper.log
printf '%s\\n' "$out"
exit $code
"""


def helper_log(session: Session) -> str:
    path = session.root / "tmp" / "launch-helper.log"
    return (
        f"what the launch helper said: {path.read_text().strip()!r}"
        if path.exists()
        else "the launch helper said nothing"
    )


def helper_binary(stack) -> Path:
    """The built `bingux-helper` the session runs, or a skip when there is none (`BINGUX_HELPER_BIN`, or the Cargo target)."""
    binary = stack.binary("bingux-helper")
    if binary is None:
        pytest.skip(
            "bingux-helper is not built: `cargo build --manifest-path services/helper/Cargo.toml` and set BINGUX_HELPER_BIN"
        )
    return binary


def start_activatable(start, plugin_stack) -> Session:
    """A session whose dock pins `FAKE_ID` and runs the real launch helper, as an installed dock does."""
    helper = helper_binary(plugin_stack)
    session = start(
        preferences(pinned=(FAKE_ID,)),
        apps=(),
        extra_files={f".local/share/applications/{FAKE_ID}.desktop": FAKE_ENTRY},
        programs={"fake-activatable": FAKE_APP, "launch-helper": LAUNCH_HELPER.format(helper=helper)},
        dbus_services={f"{FAKE_ID}.service": FAKE_SERVICE},
        env={"BINGUX_APP_LAUNCHER_HELPER": "/tmp/bin/launch-helper"},
    )
    # What the session's guardian does for a real login: a program the bus starts finds the compositor's socket.
    session.run(
        ["gdbus", "call", "--session", "--dest", "org.freedesktop.DBus", "--object-path", "/org/freedesktop/DBus",
         "--method", "org.freedesktop.DBus.UpdateActivationEnvironment", f"{{'WAYLAND_DISPLAY': '{session.display}'}}"]
    )  # fmt: skip
    return session


def fake_log(session: Session) -> list[dict]:
    path = session.root / "tmp" / "fake-activatable.log"
    return [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []


def wait_for_fake_window(session: Session, title: str | None = None) -> list[dict]:
    """The windows of the fake application once there is one (with `title`, when given); what the application was told if none comes."""

    def windows():
        return [w for w in apps_windows(session, FAKE_ID) if title is None or title in (w.get("title") or "")]

    try:
        return session.wait_until(windows, 40, f"the window of {FAKE_ID}")
    except TimeoutError as error:
        raise TimeoutError(
            f"{error}\nwhat the application was told: {fake_log(session)}\n{helper_log(session)}"
        ) from None


def run_helper(session: Session, *options: str) -> subprocess.CompletedProcess:
    """The real launch helper, run by hand in the session (a launch of the host's manager would need a user manager)."""
    helper = helper_binary(session.stack)
    return session.run(
        [str(helper), "launch-application", "--host-launch", *options, "--", f"{FAKE_ID}.desktop"], timeout=40
    )


def test_a_click_on_the_tile_of_an_app_the_bus_starts_opens_its_window(start, plugin_stack):
    """The dock starts such an application with `bingux-helper launch-application`, which used to exit as soon as GIO had queued the
    `Activate` call: the bus dropped the call with its sender while the application was still starting, and the application
    started, was told nothing and ended. The helper now returns once the application has its name on the bus."""
    session = start_activatable(start, plugin_stack)
    geometry = Geometry(session, 1)
    wait_dock(session, geometry)
    session.click(geometry.tile_x(0), geometry.y)
    windows = wait_for_fake_window(session)
    session.screenshot("the-window-after-the-click")
    assert len(windows) == 1, windows
    told = [row["event"] for row in fake_log(session)]
    # The dock passes no activation token (`design/surfaces/dock.md`), so what the compositor does with the new window is recorded,
    # not asserted: whether it comes up focused is Gnoblin's policy for a window that opened on no token.
    time.sleep(3.0)
    after = next((w for w in session.windows() if w["id"] == windows[0]["id"]), {})
    (session.artefacts / "focus-without-token.json").write_text(
        json.dumps({"focused": after.get("focused"), "window": after, "told": fake_log(session)}, indent=1)
    )
    session.screenshot("the-window-three-seconds-after")
    assert told == ["started", "activate"], f"the application was told: {told}"
    # No log assertion: a callback of the dock that waits on the machine (the box under load) would fail this test for a launch.


def test_the_helper_hands_an_activation_token_and_a_new_window_request_to_an_app_the_bus_starts(start, plugin_stack):
    """The same wait for the action that opens a new window, and the platform data of the call carry the token the helper was
    given. (The dock gives it none yet: `design/surfaces/dock.md`, "Differences from the QML shell".)"""
    session = start_activatable(start, plugin_stack)
    done = run_helper(session, f"--activation-token={TOKEN}", "--new-window")
    assert done.returncode == 0, done.stdout + done.stderr
    wait_for_fake_window(session, "new-window")
    row = next(row for row in fake_log(session) if row["event"] == "new-window")
    assert row["platform"].get("activation-token") == TOKEN, row
    assert row["platform"].get("desktop-startup-id") == TOKEN, row
    # With the application running, a plain launch asks it for a window too and returns at once.
    done = run_helper(session, f"--activation-token={TOKEN}")
    assert done.returncode == 0, done.stdout + done.stderr
    session.wait_until(lambda: len(apps_windows(session, FAKE_ID)) == 2, 20, "the second window")
    assert [row["event"] for row in fake_log(session)] == ["started", "new-window", "activate"]


# A launch helper that starts nothing: it says why, as `launch-application.py` does when it fails, and exits non-zero.
FAILING_LAUNCHER = """#!/bin/sh
echo "$@" >> /tmp/launches
echo 'BINGUX_LAUNCH_ERROR {"message": "The test launcher refused to start the application."}'
exit 1
"""


def launch_lines(session: Session) -> list[str]:
    path = session.root / "tmp" / "launches"
    return path.read_text().splitlines() if path.exists() else []


def test_the_retry_button_of_the_failure_notice_starts_the_app_again(start):
    """`shell_notify.py`: the notice of a failed launch has a Retry button, and a press of it starts the app again. The dock
    sends the notice itself, so it listens for the button on the session bus; the notifications plugin draws the card, and the
    click on its button is a real pointer click."""
    session = start(
        preferences(pinned=("alpha",)),
        apps=("alpha",),
        notifications=True,
        programs={"failing-launcher": FAILING_LAUNCHER},
        env={"BINGUX_APP_LAUNCHER_HELPER": "/tmp/bin/failing-launcher"},
    )
    geometry = Geometry(session, 1)
    wait_dock(session, geometry)
    width, height = session.size[2], session.size[3]
    column = (width - 440, 0, width, height)
    base = session.settled(column)
    session.click(geometry.tile_x(0), geometry.y)
    session.wait_until(lambda: len(launch_lines(session)) == 1, 30, "the launcher to be asked once")
    seen: dict = {}

    def toast() -> bool:
        boxes = cards(session.capture(), base, column)
        if boxes:
            seen["card"] = boxes[0]
        return bool(boxes)

    # The notice asks for ten minutes, and its toast is on screen for the 20 s a toast lasts at most (`timeoutFor`, clamped): the
    # click comes a second or so after the card stops, well inside that.
    session.wait_until(toast, 20, "the toast of the failure notice")
    time.sleep(0.4)
    shot = session.capture()
    boxes = cards(shot, base, column)
    assert boxes, "the toast is still up"
    left, top, right, bottom = boxes[0]
    session.screenshot("the-failure-notice")
    found = buttons_in(shot, boxes[0], (bottom - top - 44, bottom - top - 20))
    assert len(found) == 1, f"one button, Retry: {found} in {boxes[0]}"
    session.click((found[0][0] + found[0][1]) // 2, bottom - 28)
    session.wait_until(lambda: len(launch_lines(session)) == 2, 20, "the launcher to be asked again after Retry")
    lines = launch_lines(session)
    assert all("alpha" in line for line in lines), lines
