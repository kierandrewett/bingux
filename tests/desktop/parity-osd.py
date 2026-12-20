#!/usr/bin/env python3
"""Captures the OSD plugin in the states the QML reference set shows, for a side-by-side look (design/shell.md, "Testing").

    BINGUX_SHELL_TARGET=... GNOBLIN_PREFIX=... python3 parity-osd.py OUT_DIR [--renderer gles]

It starts a session with only the `osd` plugin on a 1920x1080 output and asks for each card through the plugin's `osd::show`
export, writing the shots under OUT_DIR/<renderer>/scale-<n>/ with the reference set's names (`21-osd-volume-visible`,
`09-osd-brightness`, ...). At scale 1 it also writes the entrance bursts (`anim-osd-volume-in/NNN_<epoch-ms>.png`), a replacement
during the fade out, and two outputs. Further cards the reference set lacks follow the same naming with `x-` in front.
"""

from __future__ import annotations

import argparse
import shutil
import time
from pathlib import Path

from bxdesktop import Session, Stack
from bxdesktop.kdl import SessionConfig, program_plugin
from PIL import Image

CARDS = {
    "21-osd-volume-visible": ("audio-volume-medium-symbolic", "Speakers", 0.63, 1.0),
    "21-osd-volume-muted-visible": ("audio-volume-muted-symbolic", "Speakers", 0.0, 1.0),
    "21-osd-mic-visible": ("microphone-sensitivity-medium-symbolic", "", 0.63, 1.0),
    "09-osd-brightness": ("display-brightness-symbolic", "", None, None),
    "x-osd-amplified": ("audio-volume-overamplified-symbolic", "Speakers", 1.25, 1.5),
    "x-osd-unavailable": ("action-unavailable-symbolic", "Brightness", None, None),
    "x-osd-unavailable-bare": ("action-unavailable-symbolic", "", None, None),
    "x-osd-keyboard-brightness": ("keyboard-brightness-symbolic", "", None, None),
    "x-osd-mic-muted": ("microphone-sensitivity-muted-symbolic", "", 0.0, 1.0),
    "x-osd-long-label": ("touchpad-disabled-symbolic", "A control whose name is far too long to fit on a card that is 360 pixels wide", None, None),
}


def start(stack, out: Path, renderer: str, scale: float, name: str) -> Session:
    binary = stack.shell_binary("bingux-shell-osd")
    config = SessionConfig(renderer=renderer, plugins=(program_plugin("osd", binary),))
    session = Session(stack, out / f"session-{name}", name=name, desktop="plugins", config=config, services=(), home_files={})
    session.start()
    session.wait_until(lambda: any(r["name"] == "osd" and r["state"] == "running" for r in session._gnoblin_json("plugin", "list")), 30, "the plugin")
    output = session._objects("output")[0]["id"]
    session.gnoblinctl("output", "call", str(output), "apply", "mode=1920x1080@60.000", f"scale={scale}")
    session.relayout()
    time.sleep(1.0)
    return session


def show(session: Session, key: str) -> None:
    icon, label, level, maximum = CARDS[key]
    numbers = [] if level is None else [str(level), str(maximum)]
    session.gnoblinctl("plugin", "call", "osd::show", icon, label, *numbers)


def save(session: Session, directory: Path, name: str) -> None:
    directory.mkdir(parents=True, exist_ok=True)
    Image.fromarray(session.capture().pixels).save(directory / f"{name}.png")


def burst(session: Session, directory: Path, frames: int) -> None:
    directory.mkdir(parents=True, exist_ok=True)
    for number in range(1, frames + 1):
        Image.fromarray(session.capture().pixels).save(directory / f"{number:03d}_{int(time.time() * 1000)}.png")


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--renderer", default="gles")
    args = parser.parse_args()
    stack = Stack.discover(desktop="plugins")
    root = args.out / args.renderer
    shutil.rmtree(root, ignore_errors=True)

    for scale in (1.0, 1.25, 1.5, 2.0):
        session = start(stack, root, args.renderer, scale, f"scale-{scale:g}")
        directory = root / f"scale-{scale:g}"
        try:
            for key in CARDS if scale == 1.0 else ("21-osd-volume-visible",):
                show(session, key)
                time.sleep(0.6)
                save(session, directory, key)
                time.sleep(2.2)
            if scale == 1.0:
                for key, name in (("21-osd-volume-visible", "anim-osd-volume-in"), ("09-osd-brightness", "anim-osd-brightness-in"), ("21-osd-mic-visible", "anim-osd-mic-in")):
                    time.sleep(2.0)
                    show(session, key)
                    burst(session, directory / name, 30)
                # Two records in sequence: the bar and the number move from the first level to the second.
                time.sleep(2.0)
                session.gnoblinctl("plugin", "call", "osd::show", "audio-volume-low-symbolic", "Speakers", "0.2", "1.0")
                time.sleep(0.7)
                session.gnoblinctl("plugin", "call", "osd::show", "audio-volume-high-symbolic", "Speakers", "0.9", "1.0")
                burst(session, directory / "x-anim-osd-level-change", 20)
                # The expiry: 1.5 s after the last record, then the fade.
                time.sleep(0.6)
                burst(session, directory / "x-anim-osd-expiry", 30)
                # A record during the fade out.
                show(session, "21-osd-volume-visible")
                time.sleep(1.5 + 0.06)
                show(session, "21-osd-mic-visible")
                burst(session, directory / "x-anim-osd-replace-during-fade", 20)
        finally:
            session.stop()

    session = start(stack, root, args.renderer, 1.0, "two-outputs")
    try:
        tool = stack.shell_binary("bingux-test-output")
        session.run([str(tool), "add", "1920", "1080", "100"])
        session.wait_until(lambda: len(session._objects("output")) == 2, 20, "the second output")
        session.relayout()
        time.sleep(3.0)
        show(session, "21-osd-volume-visible")
        time.sleep(0.6)
        save(session, root / "two-outputs", "x-osd-two-outputs")
    finally:
        session.stop()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
