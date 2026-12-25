#!/usr/bin/env python3
"""Captures the window tools plugin in the states the QML reference session can be put in, for a side-by-side look
(design/shell.md, "Testing").

    BINGUX_SHELL_TARGET=... GNOBLIN_PREFIX=... python3 parity-window-tools.py OUT_DIR [--renderer gles] [--scheme dark]

It starts a session with the window tools (the bundled window menu and alerts off, as the plugin's own tests do) and one terminal,
and writes the desktop with the window (`00-desktop-one-window`), the window menu from a right click on the title bar
(`20-window-menu`), the not-responding dialog of a terminal that was stopped (`21-not-responding`) and the identify label
(`22-identify`). The point the menu was asked for is written to `OUT_DIR/menu-point.txt`, so that a reference capture can send
its menu request for the same point and a card has the same neighbours. The names follow the reference set's.

Unpinned, the plugin follows the session's desktop settings; `--scheme dark` pins `BINGUX_COLOR_SCHEME=dark`.
"""

from __future__ import annotations

import argparse
import json
import shutil
import time
from pathlib import Path

from bxdesktop import Session, Stack
from bxdesktop.kdl import Block, SessionConfig, native_plugin, shipped_plugin
from PIL import Image


def save(session: Session, directory: Path, name: str) -> None:
    shot = session.settled()
    directory.mkdir(parents=True, exist_ok=True)
    Image.fromarray(shot.pixels).save(directory / f"{name}.png")


def window_now(session: Session, client) -> dict:
    return next(window for window in session.windows() if window["id"] == client.window["id"])


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--renderer", default="gles")
    parser.add_argument(
        "--scheme", default=None, help="BINGUX_COLOR_SCHEME to pin (default: none, so the session's own settings)"
    )
    args = parser.parse_args()
    stack = Stack.discover(desktop="plugins")
    plugin = stack.shell_plugin("bingux-shell-window-tools")
    assert plugin is not None, "build the window tools and set BINGUX_SHELL_TARGET"
    frames = stack.shell_plugin("bingux-shell-window-frames")
    assert frames is not None, "build the window frames and set BINGUX_SHELL_TARGET"
    shutil.rmtree(args.out, ignore_errors=True)
    config = SessionConfig(
        renderer=args.renderer,
        plugins=(
            # The title bar the right click lands on is the one `bingux-window-frames` draws.
            shipped_plugin("bingux-window-frames", frames),
            Block("window-management", (("check-alive-timeout", 1500),)),
            native_plugin("window-tools", plugin),
        ),
    )
    session = Session(
        stack,
        args.out / "session",
        name="window-tools",
        desktop="plugins",
        config=config,
        services=(),
        env={"BINGUX_COLOR_SCHEME": args.scheme} if args.scheme else {},
        home_files={".config/bingux/bingux.toml": "[desktop]\n"},
    )
    session.start()
    try:
        session.wait_until(
            lambda: any(
                row["name"] == "window-tools" and row["state"] == "running"
                for row in session._gnoblin_json("plugin", "list")
            ),
            30,
            "the window-tools plugin",
        )
        client = session.launch(["foot", "-T", "files", "-a", "files", "-W", "50x14", "sleep", "600"], title="files")
        session.wait_until(
            lambda: next((w for w in session.windows() if w["id"] == client.window["id"] and w.get("focused")), None),
            10,
            "files to take focus",
        )
        time.sleep(1.0)
        save(session, args.out, "00-desktop-one-window")
        window = window_now(session, client)
        top = int(window["y"])
        point = (int(window["x"] + window["width"] / 3), top - 14 if top >= 28 else top + 14)
        (args.out / "menu-point.txt").write_text(f"{point[0]} {point[1]}\n")
        session.click(*point, button="right", settle=0.8)
        time.sleep(1.0)
        save(session, args.out, "20-window-menu")
        session.key("Escape")
        time.sleep(1.0)
        pid = window_now(session, client).get("pid")
        session.run(["kill", "-STOP", str(pid)])
        try:
            time.sleep(6.0)
            save(session, args.out, "21-not-responding")
        finally:
            session.run(["kill", "-CONT", str(pid)], check=False)
        time.sleep(2.0)
        name = session._objects("output")[0].get("connector") or session._objects("output")[0].get("name")
        session.gnoblinctl("--json", "plugin", "call", "window-tools::identify", json.dumps([name]))
        time.sleep(1.0)
        save(session, args.out, "22-identify")
    finally:
        session.stop()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
