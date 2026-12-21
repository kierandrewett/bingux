#!/usr/bin/env python3
"""Captures the wallpaper plugin in the states the QML reference set shows, for a side-by-side look (design/shell.md, "Testing").

    BINGUX_SHELL_TARGET=... GNOBLIN_PREFIX=... python3 parity-wallpaper.py OUT_DIR PICTURE_A PICTURE_B [--renderer gles]

For each scale (1, 2, then 1.25 and 1.5 for the static picture) it starts a session with only the `wallpaper` plugin on a 1920x1080
output and writes: the unset desktop, picture A, picture B, the desktop menu open and with each row hovered, and, at scale 1, the
first-show and cross-fade frame bursts (`NNN_<epoch-ms>.png`, as the reference harness names them) and two outputs with a menu on
each. The names follow the reference set (`40-wallpaper-a`, `41-desktop-menu-hover-item-2`, `anim-wallpaper-first-show/`, ...).
"""

from __future__ import annotations

import argparse
import shutil
import sys
import time
from pathlib import Path

from bxdesktop import Session, Stack
from bxdesktop.kdl import SessionConfig, program_plugin
from PIL import Image


def start(stack, out: Path, renderer: str, pictures: dict[str, Path], scale: float, name: str) -> Session:
    binary = stack.shell_binary("bingux-shell-wallpaper")
    config = SessionConfig(renderer=renderer, plugins=(program_plugin("wallpaper", binary),))
    files = {f"Pictures/{key}": path.read_bytes() for key, path in pictures.items()}
    session = Session(
        stack, out / f"session-{name}", name=name, desktop="plugins", config=config, services=(), home_files=files
    )
    session.start()
    session.wait_until(
        lambda: any(
            r["name"] == "wallpaper" and r["state"] == "running" for r in session._gnoblin_json("plugin", "list")
        ),
        30,
        "the plugin",
    )
    output = session._objects("output")[0]["id"]
    session.gnoblinctl("output", "call", str(output), "apply", "mode=1920x1080@60.000", f"scale={scale}")
    session.relayout()
    time.sleep(1.0)
    return session


def prefer(session: Session, name: str) -> None:
    target = session.root / "home" / ".config" / "bingux" / "bingux.toml"
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(f'[desktop]\nwallpaper = "{session.home}/Pictures/{name}"\n')


def save(session: Session, directory: Path, name: str, settle: bool = True) -> None:
    shot = session.settled() if settle else session.capture()
    directory.mkdir(parents=True, exist_ok=True)
    Image.fromarray(shot.pixels).save(directory / f"{name}.png")


def burst(session: Session, directory: Path, frames: int) -> None:
    directory.mkdir(parents=True, exist_ok=True)
    for number in range(1, frames + 1):
        shot = session.capture()
        Image.fromarray(shot.pixels).save(directory / f"{number:03d}_{int(time.time() * 1000)}.png")


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("picture_a", type=Path)
    parser.add_argument("picture_b", type=Path)
    parser.add_argument("--renderer", default="gles")
    args = parser.parse_args()
    stack = Stack.discover(desktop="plugins")
    pictures = {"a.png": args.picture_a, "b.png": args.picture_b}
    shutil.rmtree(args.out, ignore_errors=True)

    for scale in (1.0, 2.0, 1.25, 1.5):
        label = f"scale-{scale:g}"
        directory = args.out / label
        session = start(stack, args.out, args.renderer, pictures, scale, label)
        try:
            if scale == 1.0:
                save(session, directory, "40-wallpaper-unset")
                prefer(session, "a.png")
                burst(session, directory / "anim-wallpaper-first-show", 40)
            else:
                prefer(session, "a.png")
                time.sleep(4.0)
            save(session, directory, "40-wallpaper-a")
            if scale in (1.0, 2.0):
                prefer(session, "b.png")
                if scale == 1.0:
                    time.sleep(0.2)
                    burst(session, directory / "anim-wallpaper-change-crossfade", 40)
                else:
                    time.sleep(4.0)
                save(session, directory, "40-wallpaper-b")
                prefer(session, "a.png")
                time.sleep(4.0)
                # Settled, not just captured: a picture still fading in (a loaded box takes seconds) would differ from
                # the open menu everywhere, and the card would be found at the top of the output.
                before = session.settled().pixels[..., :3].astype(int)
                session.click(700, 500, button="right")
                save(session, directory, "41-desktop-menu-open")
                # The card is where the picture changed, with its 1 px outer stroke: rows 38 px high and 2 px apart inside 8 px of
                # card (`TrayMenu.qml`). The box is in screenshot pixels, the pointer's place in logical ones.
                changed = abs(session.capture().pixels[..., :3].astype(int) - before).max(axis=-1) > 5
                rows = changed.any(axis=1).nonzero()[0]
                top = int(rows.min()) / scale
                centres = [round(top + 1 + 8 + 19 + 40 * index) for index in range(4)]
                for item, y in enumerate(centres, start=1):
                    session.move(735, y)
                    save(session, directory, f"41-desktop-menu-hover-item-{item}")
                session.key("Escape")
        finally:
            session.stop()

    # Two outputs: the first 1920x1080, the second added beside it.
    session = start(stack, args.out, args.renderer, pictures, 1.0, "two-outputs")
    try:
        prefer(session, "a.png")
        time.sleep(4.0)
        tool = stack.shell_binary("bingux-test-output")
        session.run([str(tool), "add", "1920", "1080", "100"])
        session.wait_until(lambda: len(session._objects("output")) == 2, 20, "the second output")
        session.relayout()
        time.sleep(3.0)
        directory = args.out / "two-outputs"
        save(session, directory, "50-two-outputs-idle")
        session.click(700, 500, button="right")
        save(session, directory, "50-two-outputs-menu-on-first-output")
        session.key("Escape")
        session.click(2620, 500, button="right")
        save(session, directory, "50-two-outputs-menu-on-second-output")
    finally:
        session.stop()
    return 0


if __name__ == "__main__":
    sys.exit(main())
