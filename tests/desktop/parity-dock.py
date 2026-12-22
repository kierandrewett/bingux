#!/usr/bin/env python3
"""Captures the dock plugin in the states the QML reference is taken in, for a side-by-side look (design/shell.md, "Testing").

    BINGUX_SHELL_TARGET=... GNOBLIN_PREFIX=... python3 parity-dock.py OUT_DIR [--renderer gles|software] [--reference DIR]

It starts a session with the `dock` and `bingux-notifications` plugins on a 1920x1080 output, with the apps the reference harness pins
(`harness.sh start`: five apps and the folder "Utilities"), and walks the states `parity-dock-ref.sh` walks on the reference box with the
same pointer moves, notifications and fake player (`bxdesktop/mpris.py`). With `--reference` it writes a pair for each state: the
reference on the left, the plugin on the right, cropped to the bottom middle (1:1 pixels).
"""

from __future__ import annotations

import argparse
import shutil
import stat
import sys
import time
from pathlib import Path

from bxdesktop import Client, Session, Stack
from bxdesktop.kdl import Block, SessionConfig, native_plugin
from PIL import Image, ImageDraw

BUS = "org.freedesktop.Notifications"
PATH = "/org/freedesktop/Notifications"
TILE, GAP, SECTION = 72, 4, 12
PINNED = ("bingux-files", "bingux-settings", "foot", "bingux-text-editor", "bingux-media")
FOLDER = ("bingux-calculator", "bingux-weather")
NAMES = {
    "bingux-files": ("Files", "folder"),
    "bingux-settings": ("Settings", "preferences-system"),
    "foot": ("foot", "utilities-terminal"),
    "bingux-text-editor": ("Text Editor", "text-editor"),
    "bingux-media": ("Media", "video-x-generic"),
    "bingux-calculator": ("Calculator", "accessories-calculator"),
    "bingux-weather": ("Weather", "weather-clear"),
}
STATES = (
    "00-dock-idle",
    "01-dock-hover-foot-tooltip",
    "02-app-menu-foot",
    "03-app-menu-foot-with-player",
    "04-window-menu",
    "05-folder-card",
    "06-drag-half-lifted",
    "07-drag-lifted",
    "08-app-menu-foot-with-notification",
    "09-app-menu-foot-with-five-notifications",
    "10-app-menu-foot-five-notifications-scrolled",
)
CROP = (560, 380, 1360, 1080)
# Where a state that could not be reached leaves what the screen showed (set by `main`).
DEBUG_DIR = Path(".")
LAUNCHER = """#!/bin/sh
export WAYLAND_DISPLAY={display}
while [ "$1" != "--" ]; do shift; done
shift
name="${{1%.desktop}}"
exec setsid -f foot -a "$name" -T "$name" sleep 600
"""


def entry(app_id: str) -> str:
    name, icon = NAMES[app_id]
    return f"[Desktop Entry]\nType=Application\nName={name}\nExec=foot -a {app_id} -T {app_id} sleep 600\nIcon={icon}\nStartupWMClass={app_id}\n"


def preferences() -> str:
    pinned = ", ".join(f'"{app}"' for app in PINNED)
    order = ", ".join(f'"{app}"' for app in (*PINNED, "folder:util1"))
    members = ", ".join(f'"{app}"' for app in FOLDER)
    return (
        f"[desktop]\n\n[desktop.dock_apps]\npinned_apps = [{pinned}]\norder = [{order}]\n\n"
        f'[[desktop.dock_folders]]\nid = "folder:util1"\nname = "Utilities"\ncolor = "blue"\napps = [{members}]\n'
    )


def tile_x(index: int, width: int = 1920, tiles: int = 6) -> int:
    row = tiles * TILE + (tiles - 1) * GAP
    return round((width - (row + 16)) / 2 + 8 + TILE / 2 + index * (TILE + GAP))


Y = 1080 - 8 - (TILE + 16) // 2


def start(stack: Stack, out: Path, renderer: str) -> Session:
    plugins = []
    for name, binary in (("dock", "bingux-shell-dock"), ("bingux-notifications", "bingux-shell-notifications")):
        path = stack.shell_plugin(binary)
        if path is None:
            raise SystemExit(f"{binary} is not built")
        plugins.append(native_plugin(name, path))
    config = SessionConfig(
        renderer=renderer, plugins=tuple(plugins), blocks=(Block("notification-toasts", switch=False),)
    )
    files: dict[str, bytes | str] = {f".local/share/applications/{app}.desktop": entry(app) for app in NAMES}
    files[".config/bingux/bingux.toml"] = preferences()
    session = Session(
        stack,
        out / "session",
        name="dock",
        desktop="plugins",
        config=config,
        services=(),
        env={"BINGUX_APP_LAUNCHER_HELPER": "/tmp/bin/launch-app"},
        home_files=files,
    )
    session.start()
    helper = session.root / "tmp" / "bin" / "launch-app"
    helper.parent.mkdir(parents=True, exist_ok=True)
    helper.write_text(LAUNCHER.format(display=session.display))
    helper.chmod(helper.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    session.wait_until(
        lambda: any(r["name"] == "dock" and r["state"] == "running" for r in session._gnoblin_json("plugin", "list")),
        30,
        "the dock",
    )
    output = session._objects("output")[0]["id"]
    session.gnoblinctl("output", "call", str(output), "apply", "mode=1920x1080@60.000", "scale=1")
    session.relayout()
    session.wait_until(
        lambda: (
            "gnoblin"
            in session.run(
                [
                    "gdbus",
                    "call",
                    "--session",
                    "--dest",
                    BUS,
                    "--object-path",
                    PATH,
                    "--method",
                    f"{BUS}.GetServerInformation",
                ],
                check=False,
            ).stdout.lower()
        ),
        30,
        "the notification name",
    )
    time.sleep(2.0)
    return session


def notify(session: Session, summary: str, body: str, actions: tuple[str, ...] = ()) -> None:
    listing = "[" + ", ".join(f"'{a}'" for a in actions) + "]" if actions else "@as []"
    session.run(
        ["gdbus", "call", "--session", "--dest", BUS, "--object-path", PATH, "--method", f"{BUS}.Notify", "--",
         "foot", "0", "foot", summary, body, listing, "{'urgency': <byte 1>, 'desktop-entry': <'foot'>}", "0"]
    )  # fmt: skip


def save(session: Session, directory: Path, name: str) -> None:
    shot = session.settled(timeout=15)
    directory.mkdir(parents=True, exist_ok=True)
    Image.fromarray(shot.pixels).save(directory / f"{name}.png")


def labelled(image: Image.Image, text: str) -> Image.Image:
    canvas = Image.new("RGB", (image.width, image.height + 18), (24, 24, 24))
    canvas.paste(image, (0, 18))
    ImageDraw.Draw(canvas).text((4, 3), text, fill=(230, 230, 230))
    return canvas


def pairs(reference: Path, ours: Path, out: Path) -> list[str]:
    done = []
    for name in STATES:
        if not ((reference / f"{name}.png").exists() and (ours / f"{name}.png").exists()):
            continue
        a = labelled(Image.open(reference / f"{name}.png").convert("RGB").crop(CROP), "reference (QML)")
        b = labelled(Image.open(ours / f"{name}.png").convert("RGB").crop(CROP), "plugin")
        sheet = Image.new("RGB", (a.width + b.width + 8, a.height), (60, 60, 60))
        sheet.paste(a, (0, 0))
        sheet.paste(b, (a.width + 8, 0))
        out.mkdir(parents=True, exist_ok=True)
        sheet.save(out / f"{name}.png")
        done.append(f"{name}.png")
    return done


BUS_NAME = "org.mpris.MediaPlayer2.foot"


def on_bus(session: Session) -> bool:
    return BUS_NAME in session.run(["busctl", "--user", "list", "--no-pager"], check=False).stdout


def start_player(session: Session) -> Client:
    source = Path(__file__).resolve().parent / "bxdesktop" / "mpris.py"
    target = session.root / "tmp" / "bin" / "mpris.py"
    shutil.copy(source, target)
    (session.root / "tmp" / "mpris.log").write_text("")
    player = session.spawn(
        ["python3", "/tmp/bin/mpris.py", "foot", "foot", "A song", "240", "/tmp/mpris.log"], name="mpris"
    )
    session.wait_until(lambda: on_bus(session), 20, "the player")
    return player


def stop_player(session: Session, player: Client) -> None:
    """Ends the player and waits until it has left the bus: the menus of the states after it show no player card."""
    player.end(3.0)
    session.wait_until(lambda: not on_bus(session), 20, "the player to leave the bus")


def menu_box(before: Image.Image, after: Image.Image) -> tuple[int, int, int, int] | None:
    """The box of what the menu draws over the dock: where `after` differs from `before` above the dock."""
    import numpy as np

    top, bottom = 300, Y - TILE // 2 - 2
    diff = np.abs(np.asarray(after.convert("RGB"), dtype=np.int16) - np.asarray(before.convert("RGB"), dtype=np.int16))
    mask = diff[top:bottom].max(axis=2) > 10
    rows, columns = np.nonzero(mask)
    if rows.size == 0:
        return None
    return (int(columns.min()), top + int(rows.min()), int(columns.max()) + 1, top + int(rows.max()) + 1)


def open_menu(session: Session, x: int) -> tuple[int, int, int, int]:
    idle = Image.fromarray(session.capture().pixels)
    session.click(x, Y, button="right", settle=2.5)
    shot = Image.fromarray(session.settled(timeout=15).pixels)
    box = menu_box(idle, shot)
    if box is None:
        # Keep what the screen showed before and after the click: a menu that did not open is read from these.
        idle.save(DEBUG_DIR / "menu-not-opened-before.png")
        shot.save(DEBUG_DIR / "menu-not-opened-after.png")
    assert box is not None, "the menu did not open"
    return box


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--renderer", default="gles")
    parser.add_argument("--reference", type=Path)
    args = parser.parse_args()
    stack = Stack.discover(desktop="plugins")
    shutil.rmtree(args.out, ignore_errors=True)
    directory = args.out / ("gpu" if args.renderer != "software" else "flat")
    global DEBUG_DIR
    DEBUG_DIR = directory
    directory.mkdir(parents=True, exist_ok=True)
    session = start(stack, args.out, args.renderer)
    foot = tile_x(2)
    try:
        session.move(1900, 1070)
        time.sleep(1.5)
        save(session, directory, "00-dock-idle")
        session.move(foot, Y)
        time.sleep(2.2)
        save(session, directory, "01-dock-hover-foot-tooltip")
        session.move(1900, 1070)
        session.launch(["foot", "-a", "foot", "-T", "foot", "sleep", "600"], title="foot")
        time.sleep(2.5)
        box = open_menu(session, foot)
        save(session, directory, "02-app-menu-foot")
        # The window row's "..." (pin, launch new, a separator, the heading, then the window), and its menu.
        row = box[1] + 1 + 8 + 38 + 2 + 38 + 2 + 8 + 2 + 21 + 2 + 19
        session.click(box[2] - 1 - 8 - 4 - 28 - 8 - 14, row, settle=2.0)
        save(session, directory, "04-window-menu")
        session.key("Escape")
        time.sleep(0.8)
        session.key("Escape")
        time.sleep(1.5)
        player = start_player(session)
        time.sleep(1.5)
        open_menu(session, foot)
        save(session, directory, "03-app-menu-foot-with-player")
        session.key("Escape")
        time.sleep(1.5)
        session.click(tile_x(5), Y, settle=2.5)
        save(session, directory, "05-folder-card")
        session.key("Escape")
        time.sleep(1.5)
        # Drag the first tile 35 px up (half a lift), then 90 px (the lift whole), and back.
        x = tile_x(0)
        session.move(x, Y, settle=0.3)
        session._pointer.send("press left")
        for step in range(1, 11):
            session.move(x, Y - 35 * step // 10, settle=0.05)
        time.sleep(1.0)
        save(session, directory, "06-drag-half-lifted")
        session.move(x + 10, Y - 90, settle=0.6)
        save(session, directory, "07-drag-lifted")
        session.move(x, Y, settle=0.4)
        session._pointer.send("release left")
        time.sleep(1.0)
        # A notification of the app, with a button; then four more, and the wheel over the list.
        stop_player(session, player)
        time.sleep(1.5)
        notify(
            session,
            "Ada Lovelace",
            "Lunch at noon? I booked the table by the window.",
            ("reply", "Reply", "archive", "Archive"),
        )
        time.sleep(1.5)
        box = open_menu(session, foot)
        save(session, directory, "08-app-menu-foot-with-notification")
        session.key("Escape")
        time.sleep(1.5)
        for number in range(4):
            notify(
                session,
                f"Grace Hopper {number}",
                "The build is green again, and the long report is attached for the review.",
            )
        time.sleep(1.5)
        box = open_menu(session, foot)
        save(session, directory, "09-app-menu-foot-with-five-notifications")
        session.move(box[0] + 120, box[1] + 120, settle=0.4)
        session.scroll(400, settle=1.0)
        save(session, directory, "10-app-menu-foot-five-notifications-scrolled")
    finally:
        session.stop()
    if args.reference:
        for name in pairs(args.reference, directory, args.out / "pairs" / directory.name):
            print("pair", name)
    return 0


if __name__ == "__main__":
    sys.exit(main())
