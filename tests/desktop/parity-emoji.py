#!/usr/bin/env python3
"""Captures the emoji picker plugin in the states the QML reference set shows, for a side-by-side look (design/shell.md, "Testing").

    BINGUX_SHELL_TARGET=... GNOBLIN_PREFIX=... python3 parity-emoji.py OUT_DIR [--renderer gles] [--scheme dark] [--scales 1,2]

It starts a session with only the `emoji` plugin on a 1920x1080 output, opens the card through the plugin's `emoji::open` export and
types with the virtual keyboard, writing the shots under OUT_DIR/<renderer>/scale-<n>/ with the reference set's names
(`13-emoji-picker`, `13-emoji-picker-query`). Further states the reference set lacks follow the same naming with `x-` in front: the
row of skin tones, the keyboard on a category, a choice with its footer line, the recents, an empty search.
"""

from __future__ import annotations

import argparse
import shutil
import tempfile
import time
from pathlib import Path

from bxdesktop import Session, Stack
from bxdesktop.kdl import SessionConfig, native_plugin
from PIL import Image


def start(stack, out: Path, renderer: str, scale: float, name: str, scheme: str | None, state: Path) -> Session:
    binary = stack.shell_plugin("bingux-shell-emoji")
    config = SessionConfig(renderer=renderer, plugins=(native_plugin("emoji", binary),))
    env = {"XDG_STATE_HOME": str(state)}
    if scheme:
        env["BINGUX_COLOR_SCHEME"] = scheme
    session = Session(
        stack, out / f"session-{name}", name=name, desktop="plugins", config=config, services=(), home_files={}, env=env
    )
    session.start()
    session.wait_until(
        lambda: any(r["name"] == "emoji" and r["state"] == "running" for r in session._gnoblin_json("plugin", "list")),
        30,
        "the plugin",
    )
    output = session._objects("output")[0]["id"]
    session.gnoblinctl("output", "call", str(output), "apply", "mode=1920x1080@60.000", f"scale={scale}")
    session.relayout()
    time.sleep(1.0)
    return session


def save(session: Session, directory: Path, name: str) -> None:
    directory.mkdir(parents=True, exist_ok=True)
    Image.fromarray(session.capture().pixels).save(directory / f"{name}.png")


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--renderer", default="gles")
    parser.add_argument(
        "--scheme", default=None, help="BINGUX_COLOR_SCHEME to pin for the session (default: the session's own)"
    )
    parser.add_argument("--scales", default="1,2")
    args = parser.parse_args()
    stack = Stack.discover(desktop="plugins")
    root = args.out / args.renderer
    shutil.rmtree(root, ignore_errors=True)
    for scale in (float(value) for value in args.scales.split(",")):
        state = Path(tempfile.mkdtemp(prefix="emoji-parity-"))
        session = start(stack, root, args.renderer, scale, f"scale-{scale:g}", args.scheme, state)
        directory = root / f"scale-{scale:g}"
        try:
            session.gnoblinctl("plugin", "call", "emoji::open")
            time.sleep(1.2)
            save(session, directory, "13-emoji-picker")
            session.type("smile")
            time.sleep(0.8)
            save(session, directory, "13-emoji-picker-query")
            for _ in range(5):
                session.key("BackSpace", settle=0.2)
            if scale == 1.0:
                # The tooltip of the tone button after the rest of 500 ms, and of a category tab.
                session.move(1144, 251, settle=1.4)
                save(session, directory, "x-emoji-tone-tooltip")
                session.move(845, 293, settle=1.4)
                save(session, directory, "x-emoji-category-tooltip")
                session.move(1200, 100, settle=0.4)
                # The row of tones: Tab to the button, Return opens the row, two Rights move the ring.
                session.key("Tab", settle=0.3)
                session.key("Return", settle=0.5)
                session.key("Right", settle=0.2)
                session.key("Right", settle=0.5)
                save(session, directory, "x-emoji-tone-row")
                session.key("Return", settle=0.5)
                # The keyboard on a category.
                session.key("Tab", settle=0.3)
                session.key("Right", settle=0.2)
                session.key("Right", settle=0.5)
                save(session, directory, "x-emoji-category-keyboard")
                session.key("Return", settle=0.5)
                # A choice: the footer says why it was not inserted, and the choice goes to the recents.
                session.key("Right", settle=0.2)
                session.key("Return", settle=0.6)
                save(session, directory, "x-emoji-not-inserted")
                # The recents category.
                session.key("Tab", settle=0.2)
                session.key("Tab", settle=0.2)
                session.key("Right", settle=0.5)
                session.key("Return", settle=0.6)
                save(session, directory, "x-emoji-recents")
                # Nothing matches.
                session.key("Tab", settle=0.2)
                session.type("zzzz")
                time.sleep(0.6)
                save(session, directory, "x-emoji-no-match")
                # The reference's own steps: a click on the first emoji, then the recents tab of the card opened again.
                session.key("Escape", settle=0.6)
                session.gnoblinctl("plugin", "call", "emoji::open")
                time.sleep(1.2)
                session.click(777, 338, settle=1.0)
                save(session, directory, "x-emoji-chosen-two-step")
                session.gnoblinctl("plugin", "call", "emoji::open")
                time.sleep(1.2)
                session.click(807, 293, settle=0.8)
                save(session, directory, "x-emoji-recents-clicked")
        finally:
            session.stop()
            shutil.rmtree(state, ignore_errors=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
