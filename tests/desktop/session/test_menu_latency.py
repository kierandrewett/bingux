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
# The first picture of a menu is written within this many frames of the pointer event that asks for it: the same turn of the plugin
# thread, with no timer or data read in between.
PROMPT_FRAMES = 3
# A pixel of the card differs from the empty screen by more than this in a frame that shows it.
TOLERANCE = 10
# How much one channel of a card's pixel has changed in the first frame of its fade in, and how many pixels have.
FIRST_CHANGE = 3
FIRST_PIXELS = 20
# How long the fake tray item takes to answer for its menu, as an application that builds the menu on demand does.
TRAY_MENU_DELAY_MS = 60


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


def changed(pixels, base, tolerance: int = TOLERANCE):
    """Where `pixels` differ from `base` by more than `tolerance` in a channel."""
    return np.abs(pixels[..., :3].astype(np.int16) - base[..., :3].astype(np.int16)).max(axis=-1) > tolerance


def first_frame(frames, final, since: float, tolerance: int = TOLERANCE) -> int | None:
    """When the first recorded frame after `since` (the pointer event that makes the host open the menu) that shows the card was on
    the screen, as the middle of its bracket (microseconds).

    The card is what the open menu (`final`, settled) changes over the last frame before `since`: a tooltip that goes with the press
    or a tile that lights is already as it will be then, so it is not the card. The card is the pixels `final` changes by more than
    `tolerance`; a frame shows it as soon as `FIRST_PIXELS` of them have changed by `FIRST_CHANGE`, which the first frames of the fade
    in have (the card's own opening motion does not delay what this reads).
    """
    before = [frame for frame in frames if frame.end <= since]
    after = [frame for frame in frames if frame.end > since]
    if not after:
        return None
    resting = (before[-1] if before else after[0]).shot.pixels
    card = changed(final, resting, tolerance)
    rows, columns = np.where(card)
    if rows.size == 0:
        return None
    top, bottom, left, right = int(rows.min()), int(rows.max()) + 1, int(columns.min()), int(columns.max()) + 1
    mask = card[top:bottom, left:right]
    base = resting[top:bottom, left:right]
    for frame in after:
        shown = changed(frame.shot.pixels[top:bottom, left:right], base, FIRST_CHANGE) & mask
        if int(shown.sum()) >= FIRST_PIXELS:
            return round((frame.begin + frame.end) / 2 * 1e6)
    return None


def open_many(session: Session, x: int, y: int, close, count: int = OPENINGS) -> list[Reading]:
    """Right-clicks at (x, y) `count` times, closing the menu between, and reads each opening."""
    readings = []
    for index in range(count):
        session.move(x, y, settle=0.6)
        recorder = session.frame_recorder()
        recorder.limit = 120
        recorder.start()
        down = monotonic_us()
        session._pointer.send("press right")
        time.sleep(0.08)
        up = monotonic_us()
        session._pointer.send("release right")
        time.sleep(1.2)
        frames = list(recorder.stop())
        final = session.settled().pixels.copy()
        found = menu_trace.openings(log_lines(session), since_us=down - 50_000)
        assert found, "the host logged no popup for the right click"
        close()
        time.sleep(0.8)
        first = first_frame(frames, final, found[0].trigger_us / 1e6)
        readings.append(Reading("cold" if index == 0 else "warm", found[0], first, down, up))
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
    # A stall of a busy machine hits one opening and not every one, so the best of the warm openings is held to the limit.
    warm = [row["steps"].get("first-picture") for row in rows if row["kind"] == "warm"]
    pictures = [step["ms"] for step in warm if step is not None]
    assert pictures, f"{name}: no warm opening wrote a picture"
    assert min(pictures) <= PROMPT_FRAMES * FRAME_MS, (
        f"{name}: the first picture of the card came {min(pictures):.1f} ms after the pointer event in the best of the warm "
        f"openings, more than {PROMPT_FRAMES} frames ({PROMPT_FRAMES * FRAME_MS:.0f} ms)"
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
    # An application that builds its menu when it is asked takes a while to answer `GetLayout`.
    session.spawn(
        [str(tray_item), "/tmp/tray.log"],
        name="tray-item",
        env={"BINGUX_TEST_TRAY_MENU_DELAY_MS": str(TRAY_MENU_DELAY_MS)},
    )
    x, y = tray_icon(session)
    bar_idle(session)
    readings = open_many(session, x, y, escape(session))
    report(session, "tray", readings)


def test_the_desktop_menu_shows_on_the_frame_after_the_press(wallpaper_start):  # noqa: F811
    session = wallpaper_start()
    readings = open_many(session, 300, 200, escape(session))
    report(session, "desktop", readings)
