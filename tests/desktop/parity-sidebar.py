#!/usr/bin/env python3
"""Captures the sidebar plugin in the states the QML reference set shows, for a side-by-side look (design/shell.md, "Testing").

    BINGUX_SHELL_TARGET=... GNOBLIN_PREFIX=... python3 parity-sidebar.py OUT_DIR [--renderer gles] [--scheme default]

It starts a session with the `top-bar` and `sidebar` plugins on a 1920x1080 output, opens the sidebar through the plugin's
`sidebar::open` export and selects each panel through `sidebar::select`, writing the shots under OUT_DIR/<renderer>/ with the
reference set's names (`11-sidebar`, `11-sidebar-media`, `11-sidebar-tasks`, `11-sidebar-notes`, `11-sidebar-monitor`,
`11-sidebar-calendar`). The reference's terminal panel read "not available on this system" (the QML's terminal widget was not
installed there), so the first pair compares a terminal with that message. Further states the reference set lacks follow with `x-`
in front: the closed pill at rest, a note being typed, a task added, and the content menu.
"""

from __future__ import annotations

import argparse
import shutil
import time
from pathlib import Path

from bxdesktop import Session, Stack
from bxdesktop.kdl import Block, SessionConfig, native_plugin
from PIL import Image

WIDTH, HEIGHT = 1920, 1080
PANEL_LEFT = WIDTH - 576
PANELS = ("media", "tasks", "notes", "monitor", "calendar")


def start(stack, out: Path, renderer: str, name: str, scheme: str | None) -> Session:
    sidebar = stack.shell_plugin("bingux-shell-sidebar")
    bar = stack.shell_plugin("bingux-shell-top-bar")
    config = SessionConfig(
        renderer=renderer,
        plugins=(
            Block("safe-areas", switch=True),
            native_plugin("top-bar", bar),
            native_plugin("sidebar", sidebar),
        ),
    )
    env = {"BINGUX_REDUCED_MOTION": "1"}
    if scheme:
        env["BINGUX_COLOR_SCHEME"] = scheme
    session = Session(
        stack, out / f"session-{name}", name=name, desktop="plugins", config=config, services=(), home_files={}, env=env
    )
    session.start()
    for plugin in ("top-bar", "sidebar"):
        session.wait_until(
            lambda plugin=plugin: any(
                r["name"] == plugin and r["state"] == "running" for r in session._gnoblin_json("plugin", "list")
            ),
            30,
            f"the {plugin} plugin",
        )
    output = session._objects("output")[0]["id"]
    session.gnoblinctl("output", "call", str(output), "apply", "mode=1920x1080@60.000", "scale=1")
    session.relayout()
    time.sleep(1.5)
    return session


def call(session: Session, function: str, *args: str) -> str:
    return session.gnoblinctl("plugin", "call", f"sidebar::{function}", *args).strip()


def save(session: Session, directory: Path, name: str) -> None:
    directory.mkdir(parents=True, exist_ok=True)
    Image.fromarray(session.capture().pixels).save(directory / f"{name}.png")


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--renderer", default="gles")
    parser.add_argument("--scheme", default=None, help="BINGUX_COLOR_SCHEME to pin (default: the session's own)")
    args = parser.parse_args()
    stack = Stack.discover(desktop="plugins")
    root = args.out / args.renderer
    shutil.rmtree(root, ignore_errors=True)
    session = start(stack, root, args.renderer, "sidebar", args.scheme)
    try:
        session.move(WIDTH // 2, HEIGHT // 2)
        time.sleep(1.0)
        save(session, root, "x-sidebar-closed")
        call(session, "open")
        time.sleep(2.0)
        save(session, root, "11-sidebar")
        for panel in PANELS:
            call(session, "select", panel)
            time.sleep(2.0)
            save(session, root, f"11-sidebar-{panel}")
        call(session, "select", "tasks")
        time.sleep(1.0)
        session.click(PANEL_LEFT + 16 + 120, 40 + 22)
        session.type("buy milk")
        session.key("Return")
        time.sleep(1.0)
        save(session, root, "x-sidebar-tasks-one")
        call(session, "select", "notes")
        time.sleep(1.0)
        session.click(PANEL_LEFT + 200, 200)
        session.type("# A heading\n\nSome text with a - list:\n- one\n- two")
        time.sleep(1.0)
        save(session, root, "x-sidebar-notes-typed")
        session.click(PANEL_LEFT + 60, 16)
        time.sleep(1.0)
        save(session, root, "x-sidebar-menu")
    finally:
        session.stop()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
