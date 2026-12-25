#!/usr/bin/env python3
"""Captures the capture tool plugin in the states the QML reference set shows, for a side-by-side look (design/shell.md, "Testing").

    BINGUX_SHELL_TARGET=... GNOBLIN_PREFIX=... python3 parity-capture.py OUT_DIR [--renderer gles] [--scheme dark] [--scales 1,2]

It starts a session with only the `bingux-capture` plugin on a 1920x1080 output, opens the tool with Alt+S and drives it with the virtual
pointer and keyboard, writing the shots under OUT_DIR/<renderer>/scale-<n>/ with the reference set's name (`12-capture-tool`). Further
states the reference set lacks follow the same naming with `x-` in front: the settings page of a screenshot and of a recording with
Advanced open, the recording mode, the screen target, the window target, a handle under the pointer, a region near the top, a toolbar
that was dragged, and the tooltip of the shutter. The reference has the bar and the dock in the picture; this session has neither.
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


def start(stack, out: Path, renderer: str, scale: float, name: str, scheme: str | None, settings: Path) -> Session:
    binary = stack.shell_plugin("bingux-shell-capture")
    config = SessionConfig(renderer=renderer, plugins=(native_plugin("bingux-capture", binary),))
    env = {"BINGUX_CAPTURE_SETTINGS_PATH": str(settings)}
    if scheme:
        env["BINGUX_COLOR_SCHEME"] = scheme
    session = Session(
        stack, out / f"session-{name}", name=name, desktop="plugins", config=config, services=(), home_files={}, env=env
    )
    session.start()
    session.wait_until(
        lambda: any(
            r["name"] == "bingux-capture" and r["state"] == "running" for r in session._gnoblin_json("plugin", "list")
        ),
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
        work = Path(tempfile.mkdtemp(prefix="capture-parity-"))
        session = start(stack, root, args.renderer, scale, f"scale-{scale:g}", args.scheme, work / "capture.ini")
        directory = root / f"scale-{scale:g}"
        try:
            session.key("Alt_L", "s", settle=0.3)
            time.sleep(1.5)
            save(session, directory, "12-capture-tool")
            if scale != 1.0:
                continue
            # A handle under the pointer: the top edge's marker turns to the accent.
            session.move(960, 216, settle=0.6)
            save(session, directory, "x-capture-handle-hover")
            session.move(960, 700, settle=0.3)
            # The shutter's tooltip, after its delay.
            session.move(960, 1016, settle=1.2)
            save(session, directory, "x-capture-shutter-tooltip")
            session.move(1300, 700, settle=0.3)
            # The recording mode.
            session.click(871, 1016, settle=0.6)
            save(session, directory, "x-capture-recording")
            session.click(837, 1016, settle=0.4)
            # The target buttons.
            session.click(960, 936, settle=0.6)
            save(session, directory, "x-capture-screen")
            session.click(861, 936, settle=0.4)
            # A region near the top of the output, so its label goes inside the border.
            session.drag((600, 20), (1100, 400))
            time.sleep(0.6)
            save(session, directory, "x-capture-region-top")
            # The settings page.
            session.click(1086, 1016, settle=1.2)
            save(session, directory, "x-capture-settings")
            session.key("Escape", settle=0.8)
            # A toolbar that was dragged.
            session.drag((960, 1060), (700, 600))
            time.sleep(0.6)
            save(session, directory, "x-capture-toolbar-dragged")
            # Tab puts the focus ring on the first button of the toolbar, and on the close button after the last.
            session.key("Tab", settle=0.5)
            save(session, directory, "x-capture-toolbar-focus-ring")
        finally:
            session.stop()
            shutil.rmtree(work, ignore_errors=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
