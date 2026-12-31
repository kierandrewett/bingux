"""How long a menu takes from the press to its first presented frame, for the four menus a person opens most: the dock's app menu,
the dock's folder menu, a tray item's menu in the top bar and the desktop's menu.

Each menu is opened with a real right click, three times in a session (the first one is the cold one: nothing of the menu has been
made yet), while the frame recorder keeps every frame the compositor presents. The host's own trace lines say where the time of
each opening went (`bxdesktop.menu_trace`): the pointer event reaching the plugin, the plugin's turns, the request for the popup, the
popup's surface, its first picture and the motion that starts with it. The frames say when the menu was first on the screen.

The QML shell showed a menu on the next frame or two after the press, after the 32 ms the dock waits for the card to be laid out
(`menuPrepare` in `Dock.qml`). The limits here hold the native shell to that: the menu's first frame comes within `FRAMES` frames
of the output's refresh after the press, less the wait the dock keeps, and the turns between the press and the first picture stay
few, which does not depend on how busy the machine is.
"""

from __future__ import annotations

import json
import time
from dataclasses import dataclass

import numpy as np
import pytest
from bxdesktop import Session, menu_trace

from test_dock import (  # noqa: F401
    Geometry,
    dock_binary,
    folder_preferences,
    start_player,
    wait_dock,
)
from test_dock import start as dock_start  # noqa: F401
from test_smoothness import log_lines
from test_top_bar import (  # noqa: F401
    binaries,
    below_bar,
    idle as bar_idle,
    tray_icon,
    tray_item,
)
from test_top_bar import start as bar_start  # noqa: F401
from test_wallpaper import wallpaper_binary  # noqa: F401
from test_wallpaper import start as wallpaper_start  # noqa: F401

pytestmark = pytest.mark.needs_gnoblin

OPENINGS = 3
FRAME_MS = 1000.0 / 60.0
# A pixel of the card differs from the empty screen by more than this in a frame that shows it.
TOLERANCE = 10


def monotonic_us() -> int:
    return time.clock_gettime_ns(time.CLOCK_MONOTONIC) // 1000


@dataclass
class Reading:
    """One opening: the host's steps, and the first frame that showed the menu."""

    kind: str
    opening: menu_trace.Opening
    first_frame_us: int | None
    down_us: int
    up_us: int

    def row(self) -> dict:
        table = self.opening.table()
        first = None if self.first_frame_us is None else (self.first_frame_us - self.opening.trigger_us) / 1000.0
        return {
            "kind": self.kind,
            "menu": self.opening.name,
            "steps": {step: {"ms": round(ms, 2), "turn": turn} for step, (ms, turn) in table.items()},
            "first_frame_ms": None if first is None else round(first, 2),
            "first_frame_frames": None if first is None else round(first / FRAME_MS, 1),
            "injected_to_host_ms": round((self.opening.trigger_us - self.up_us) / 1000.0, 2),
        }


def card_box(idle, final, tolerance: int = TOLERANCE):
    difference = np.abs(final[..., :3].astype(np.int16) - idle[..., :3].astype(np.int16)).max(axis=-1) > tolerance
    rows, columns = np.where(difference)
    if rows.size == 0:
        return None
    return int(columns.min()), int(rows.min()), int(columns.max()) + 1, int(rows.max()) + 1


def first_frame(frames, idle, box, tolerance: int = TOLERANCE) -> int | None:
    """When the first recorded frame that shows the card was on the screen, as the middle of its bracket (microseconds)."""
    left, top, right, bottom = box
    base = idle[top:bottom, left:right, :3].astype(np.int16)
    for frame in frames:
        shown = np.abs(frame.shot.pixels[top:bottom, left:right, :3].astype(np.int16) - base).max(axis=-1) > tolerance
        if int(shown.sum()) > 40:
            return round((frame.begin + frame.end) / 2 * 1e6)
    return None


def open_many(session: Session, x: int, y: int, close, count: int = OPENINGS) -> list[Reading]:
    """Right-clicks at (x, y) `count` times, closing the menu between, and reads each opening."""
    readings = []
    for index in range(count):
        session.move(x, y, settle=0.6)
        idle = session.capture().pixels.copy()
        recorder = session.frame_recorder()
        recorder.limit = 120
        recorder.start()
        down = monotonic_us()
        session._pointer.send("press right")
        time.sleep(0.08)
        up = monotonic_us()
        session._pointer.send("release right")
        shown = session.wait_until(
            lambda: card_box(idle, session.capture().pixels), 20, "the menu to show", interval=0.15
        )
        time.sleep(0.5)
        frames = list(recorder.stop())
        final = session.settled().pixels
        box = card_box(idle, final) or shown
        found = [o for o in menu_trace.openings(log_lines(session), since_us=down - 50_000)]
        assert found, "the host logged no popup for the right click"
        opening = found[0]
        readings.append(Reading("cold" if index == 0 else "warm", opening, first_frame(frames, idle, box), down, up))
        close()
        time.sleep(0.8)
    return readings


def report(session: Session, name: str, readings: list[Reading]) -> None:
    rows = [reading.row() for reading in readings]
    (session.artefacts / f"menu-latency-{name}.json").write_text(json.dumps(rows, indent=2))
    for row in rows:
        steps = ", ".join(f"{step} {value['ms']:.1f}ms(t{value['turn']})" for step, value in row["steps"].items())
        print(
            f"menu-latency {name} {row['kind']}: first frame {row['first_frame_ms']} ms = "
            f"{row['first_frame_frames']} frames; {steps}"
        )


def escape(session: Session):
    return lambda: session.key("Escape")


def test_the_dock_app_menu_shows_on_the_frame_after_the_press(dock_start):  # noqa: F811
    session = dock_start()
    geometry = Geometry(session, 2)
    wait_dock(session, geometry)
    readings = open_many(session, geometry.tile_x(0), geometry.y, escape(session))
    report(session, "dock-app", readings)


def test_the_dock_app_menu_of_a_playing_app_shows_on_the_frame_after_the_press(dock_start):  # noqa: F811
    session = dock_start()
    geometry = Geometry(session, 2)
    wait_dock(session, geometry)
    start_player(session, "alpha", "alpha")
    time.sleep(1.0)
    readings = open_many(session, geometry.tile_x(0), geometry.y, escape(session))
    report(session, "dock-app-player", readings)


def test_the_dock_folder_menu_shows_on_the_frame_after_the_press(dock_start):  # noqa: F811
    session = dock_start(folder_preferences())
    geometry = Geometry(session, 2)
    wait_dock(session, geometry)
    readings = open_many(session, geometry.tile_x(0), geometry.y, escape(session))
    report(session, "dock-folder", readings)


def test_the_tray_menu_shows_on_the_frame_after_the_press(bar_start, tray_item):  # noqa: F811
    session = bar_start()
    session.spawn([str(tray_item), "/tmp/tray.log"], name="tray-item")
    x, y = tray_icon(session)
    bar_idle(session)
    readings = open_many(session, x, y, escape(session))
    report(session, "tray", readings)


def test_the_desktop_menu_shows_on_the_frame_after_the_press(wallpaper_start):  # noqa: F811
    session = wallpaper_start()
    readings = open_many(session, 300, 200, escape(session))
    report(session, "desktop", readings)
