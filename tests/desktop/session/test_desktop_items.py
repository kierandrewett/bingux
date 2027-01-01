"""The desktop-items plugin in a real Gnoblin session (design/surfaces/desktop-items.md).

Each test starts its own headless Gnoblin with the `desktop-items` plugin (and, where the right click on the empty desktop is the
point, the wallpaper), a private home whose `Desktop` folder holds the files, and the virtual keyboard and pointer. What it checks is
read from screenshots and from what the plugin does to the home: tiles are drawn, a double click starts the launcher helper or
`xdg-open` with the file, a rubber band and a click select, a drag moves a tile and the place is the same in the next session, a file
added from outside is drawn at once, the item menu opens and moves a file to the Trash, and a right click on the empty desktop is the
wallpaper's menu.

The tile is the Files app's own; the pixel comparison with its icon view is `crates/ui` `desktop_pixels_tests`, which draws both from
one listing and needs the two to be equal byte for byte.

Run with `--renderer software` and `--renderer gles`.
"""

from __future__ import annotations

import json
import stat
import time
from pathlib import Path

import pytest
from bxdesktop import Session
from bxdesktop.kdl import SessionConfig, native_plugin

pytestmark = pytest.mark.needs_gnoblin

# One tile at 64 px icons: 96 wide, 120 high (`Metrics::tile_height`), 8 px apart and from the edges.
TILE_W, TILE_H, GAP = 96, 120, 8


def tile_box(session: Session, column: int, line: int) -> tuple[int, int, int, int]:
    """The tile of cell (column, line), as a box in the screenshot (left, top, right, bottom)."""
    left, top, _, _ = session.size
    x = left + GAP + column * (TILE_W + GAP)
    y = top + GAP + line * (TILE_H + GAP)
    return (x, y, x + TILE_W, y + TILE_H)


def middle(box: tuple[int, int, int, int]) -> tuple[int, int]:
    return ((box[0] + box[2]) // 2, (box[1] + box[3]) // 2 - 10)


@pytest.fixture
def binary(plugin_stack):
    found = plugin_stack.shell_plugin("bingux-shell-desktop-items")
    if found is None:
        pytest.skip(
            "bingux-shell-desktop-items is not built: `cargo build --manifest-path shell/Cargo.toml` and set BINGUX_SHELL_TARGET"
        )
    return found


@pytest.fixture
def start(request, plugin_stack, artifact_root, binary):
    """A function that starts a session with the plugin; every session it made is stopped afterwards."""
    sessions: list[Session] = []

    def start(files=None, *, wallpaper=False, name="", env=None, outputs="primary") -> Session:
        plugins = [native_plugin("desktop-items", binary, outputs=outputs, icon_size=64)]
        if wallpaper:
            wallpaper_binary = plugin_stack.shell_plugin("bingux-shell-wallpaper")
            if wallpaper_binary is None:
                pytest.skip("bingux-shell-wallpaper is not built")
            plugins.insert(0, native_plugin("wallpaper", wallpaper_binary))
        config = SessionConfig(renderer=request.config.getoption("--renderer"), plugins=tuple(plugins))
        label = f"desktop-items-{request.node.name}{name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            env={"BINGUX_SETTINGS_BIN": "bingux-settings", **(env or {})},
            home_files=files or {},
        )
        sessions.append(session)
        session.start()
        session.wait_until(lambda: plugin_state(session) == "running", 30, "the desktop-items plugin to run")
        return session

    yield start
    for session in sessions:
        session.stop()
        session.assert_ended()


def plugin_state(session: Session) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == "desktop-items"), {}).get("state")


def desktop(session: Session) -> Path:
    return session.root / "home" / "Desktop"


def state_file(session: Session) -> Path:
    return session.root / "home" / ".local" / "state" / "bingux" / "desktop-items.json"


def program(session: Session, name: str, body: str) -> Path:
    """A program in the session's PATH (`/tmp/bin`)."""
    path = session.root / "tmp" / "bin" / name
    path.write_text(f"#!/bin/sh\n{body}\n")
    path.chmod(path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    return path


def double_click(session: Session, point: tuple[int, int]) -> None:
    """Two presses at one place inside the view's 400 ms: the default click's settling is longer than that."""
    session.move(*point)
    session.click(settle=0.03, hold=0.03)
    session.click(settle=0.4, hold=0.03)


def drawn(session: Session, column: int, line: int) -> bool:
    """Whether the tile of a cell shows something: the empty desktop is one flat colour."""
    return not session.capture().is_blank(tile_box(session, column, line))


FILES = {
    "Desktop/Projects/": b"",
    "Desktop/a.txt": "a\n",
    "Desktop/b.txt": "b\n",
}


def files(extra: dict | None = None) -> dict:
    """The home files: folders are written as an empty `keep` file inside them."""
    result: dict[str, bytes | str] = {}
    for path, content in {**FILES, **(extra or {})}.items():
        result[path + "keep" if path.endswith("/") else path] = content
    return result


def test_the_files_of_the_desktop_folder_are_drawn_as_tiles_down_the_first_column(start):
    session = start(files())
    session.wait_until(lambda: drawn(session, 0, 0), 30, "the first tile", interval=0.4)
    session.screenshot("tiles")
    for line in range(3):
        assert drawn(session, 0, line), f"cell (0, {line}) holds a tile"
    assert not drawn(session, 1, 0), "the next column is empty"


def test_a_double_click_starts_a_launcher_through_the_helper_and_opens_a_file_with_xdg_open(start):
    # The programs and their log live in the session's own /tmp: the sandbox does not see the test runner's.
    launcher = "[Desktop Entry]\nType=Application\nName=Marker\nExec=/bin/true\nIcon=applications-other\n"
    session = start(
        files({"Desktop/Z launcher.desktop": launcher}),
        env={"BINGUX_APP_LAUNCHER_HELPER": "/tmp/bin/helper"},
    )
    log = session.root / "tmp" / "launched.log"
    program(session, "helper", 'echo "helper $@" >> /tmp/launched.log')
    program(session, "xdg-open", 'echo "open $@" >> /tmp/launched.log')
    session.wait_until(lambda: drawn(session, 0, 3), 30, "the launcher's tile", interval=0.4)
    # a.txt is the second tile of the first column (the folder comes first).
    point = middle(tile_box(session, 0, 1))
    double_click(session, point)
    session.wait_until(lambda: log.exists() and "a.txt" in log.read_text(), 20, "the file to open")
    assert "a.txt" in log.read_text()
    point = middle(tile_box(session, 0, 3))
    double_click(session, point)
    session.wait_until(lambda: "helper" in log.read_text(), 20, "the launcher to start")
    line = next(line for line in log.read_text().splitlines() if line.startswith("helper"))
    assert line.endswith("Desktop/Z launcher.desktop"), line
    assert "--notify-errors" in line


def test_a_click_selects_a_tile_and_a_rubber_band_selects_the_tiles_it_covers(start):
    session = start(files())
    session.wait_until(lambda: drawn(session, 0, 2), 30, "the tiles", interval=0.4)
    rest = session.settled()
    session.click(*middle(tile_box(session, 0, 1)))
    one = session.settled()
    session.screenshot("one-selected")
    assert one.changed_fraction(rest, box=tile_box(session, 0, 1), tolerance=4) > 0.05, "the clicked tile is lit"
    # A rubber band from empty space on the right, over the first two tiles: what it selects is what Delete takes to the Trash.
    left, top, width, height = session.size
    first, second = tile_box(session, 0, 0), tile_box(session, 0, 1)
    session.drag((left + 400, second[3] - 6), (first[0] + 40, first[1] + 20))
    session.screenshot("banded")
    session.key("Delete")
    session.wait_until(lambda: not (desktop(session) / "a.txt").exists(), 20, "the tiles under the band to be deleted")
    assert not (desktop(session) / "Projects").exists(), "the first tile was under the band"
    assert (desktop(session) / "b.txt").exists(), "the third tile was not"


def test_a_dragged_tile_keeps_its_place_in_the_next_session(start):
    session = start(files())
    session.wait_until(lambda: drawn(session, 0, 0), 30, "the tiles", interval=0.4)
    session.wait_until(lambda: state_file(session).exists(), 30, "the places to be saved")
    start_point = middle(tile_box(session, 0, 1))  # a.txt
    end_point = middle(tile_box(session, 3, 2))
    session.drag(start_point, end_point)
    session.wait_until(
        lambda: json.loads(state_file(session).read_text())["outputs"]["primary"].get("a.txt") == [3, 2],
        20,
        "a.txt to be at cell (3, 2)",
    )
    saved = state_file(session).read_text()
    assert drawn(session, 3, 2), "the tile is drawn at its new cell"
    assert not drawn(session, 0, 1), "and not at the old one"
    session.stop()
    # The next session reads the same places: without them a.txt would take the first free cell, the second of the column.
    restarted = start(files() | {".local/state/bingux/desktop-items.json": saved}, name="-restarted")
    restarted.wait_until(lambda: drawn(restarted, 3, 2), 30, "the tile at its kept place", interval=0.4)
    assert not drawn(restarted, 0, 1)


def test_a_file_added_from_outside_is_drawn_at_once(start):
    session = start(files())
    session.wait_until(lambda: drawn(session, 0, 0), 30, "the tiles", interval=0.4)
    assert not drawn(session, 0, 3)
    (desktop(session) / "new file.txt").write_text("hello\n")
    session.wait_until(lambda: drawn(session, 0, 3), 15, "the new file's tile", interval=0.3)


def test_the_item_menu_opens_on_a_right_click_and_move_to_trash_takes_the_file_off_the_desktop(start):
    session = start(files())
    session.wait_until(lambda: drawn(session, 0, 1), 30, "the tiles", interval=0.4)
    before = session.settled()
    session.click(*middle(tile_box(session, 0, 1)), button="right")
    session.wait_until(
        lambda: session.capture().find_text("Move to Trash") is not None, 30, "the item menu", interval=0.5
    )
    session.screenshot("item-menu")
    box = session.capture().find_text("Move to Trash")
    session.click((box[0] + box[2]) // 2, (box[1] + box[3]) // 2)
    session.wait_until(lambda: not (desktop(session) / "a.txt").exists(), 20, "a.txt to leave the desktop")
    trash = session.root / "home" / ".local" / "share" / "Trash" / "files" / "a.txt"
    session.wait_until(trash.exists, 20, "a.txt to be in the Trash")
    session.wait_until(
        lambda: session.capture().changed_fraction(before, tolerance=6) > 0.0, 10, "the desktop to redraw"
    )


def test_delete_with_the_keyboard_moves_the_selected_file_to_the_trash(start):
    session = start(files())
    session.wait_until(lambda: drawn(session, 0, 2), 30, "the tiles", interval=0.4)
    session.click(*middle(tile_box(session, 0, 2)))  # b.txt
    session.key("Delete")
    session.wait_until(lambda: not (desktop(session) / "b.txt").exists(), 20, "b.txt to leave the desktop")
    assert (desktop(session) / "a.txt").exists()


def test_a_right_click_on_the_empty_desktop_is_the_wallpapers_menu(start):
    session = start(files(), wallpaper=True)
    session.wait_until(lambda: drawn(session, 0, 0), 30, "the tiles", interval=0.4)
    left, top, width, height = session.size
    before = session.settled()
    x, y = left + width // 2, top + height // 2
    session.click(x, y, button="right")
    # The wallpaper's card is 220 px wide and 174 high with its corner at the pointer.
    card = (x + 20, y + 20, x + 200, y + 150)
    session.wait_until(
        lambda: session.capture().changed_fraction(before, box=card, tolerance=6) > 0.5,
        30,
        "the desktop menu",
        interval=0.5,
    )
    session.screenshot("desktop-menu")
    session.key("Escape")
    time.sleep(0.5)


def test_with_outputs_all_the_folder_shows_on_the_one_output_of_a_session_too(start):
    session = start(files(), outputs="all")
    session.wait_until(lambda: drawn(session, 0, 0), 30, "the tiles", interval=0.4)
