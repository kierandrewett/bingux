#!/usr/bin/env python3
"""Captures the workspace change label of the window tools plugin, and measures it the way the QML reference card is measured
(design/surfaces/window-tools.md, "Parity").

    BINGUX_SHELL_TARGET=... GNOBLIN_PREFIX=... python3 parity-workspace-change.py OUT_DIR [--renderer gles] [--scheme dark] [--scale 1]
    python3 parity-workspace-change.py --reference REFERENCE_FRAMES_DIR REFERENCE_FIRST_FRAME OUT_DIR

The first form starts a session with three workspaces and the window tools, changes to the second and writes the screen with the
label up (`label.png`) and its measurements (`measure.json`): the card's box, the boxes of its two lines of text and the card's
colour, all in logical pixels from the output's own corner. The second form measures a frame of the reference session's
`anim-workspace-switch-2` burst against its first frame the same way, so the two files can be set side by side.
"""

from __future__ import annotations

import argparse
import json
import shutil
import time
from pathlib import Path

import numpy as np
from PIL import Image


def card_box(
    frame: np.ndarray, base: np.ndarray, region_top: int, region_bottom: int | None = None
) -> tuple[int, int, int, int] | None:
    """The box of what differs from `base` between `region_top` and `region_bottom`: the card."""
    difference = np.abs(frame.astype(int) - base.astype(int))[region_top:region_bottom].max(axis=2) > 25
    rows, columns = np.nonzero(difference)
    if not len(rows):
        return None
    return int(columns.min()), int(rows.min()) + region_top, int(columns.max()) + 1, int(rows.max()) + 1 + region_top


def lines(frame: np.ndarray, box: tuple[int, int, int, int], scale: float) -> list[tuple[int, int, int, int]]:
    """The boxes of the lines of text inside the card, from the top, in physical pixels: rows that hold a pixel much lighter or
    darker than the card's own median colour, joined where fewer than 3 logical pixels apart."""
    left, top, right, bottom = box
    inset = int(10 * scale)
    inside = frame[top + inset : bottom - inset, left + inset : right - inset].astype(int)
    fill = np.median(inside.reshape(-1, 3), axis=0)
    marked = np.abs(inside - fill).max(axis=2) > 70
    found: list[list[int]] = []
    for row in range(marked.shape[0]):
        if marked[row].any():
            if found and row - found[-1][1] <= int(3 * scale):
                found[-1][1] = row
            else:
                found.append([row, row])
    boxes = []
    for first, last in found:
        columns = np.nonzero(marked[first : last + 1].any(axis=0))[0]
        boxes.append(
            (
                left + inset + int(columns[0]),
                top + inset + first,
                left + inset + int(columns[-1]) + 1,
                top + inset + last + 1,
            )
        )
    return boxes


def measure(frame: np.ndarray, base: np.ndarray, scale: float, band: tuple[int, int | None] | None = None) -> dict:
    """`band` is the rows the card can be in: the bottom third of the output unless the reference's dock is in it."""
    height = frame.shape[0]
    box = card_box(frame, base, *(band or (int(height * 2 / 3), None)))
    assert box is not None, "no card in the frame"
    texts = lines(frame, box, scale)
    logical = lambda b: [round(v / scale, 1) for v in b]  # noqa: E731
    left, top, right, bottom = box
    middle = frame[(top + bottom) // 2, left + int(8 * scale)]
    return {
        "scale": scale,
        "output": [round(frame.shape[1] / scale, 1), round(height / scale, 1)],
        "card": logical(box),
        "width": round((right - left) / scale, 1),
        "height": round((bottom - top) / scale, 1),
        "centre_offset": round(((left + right) / 2 - frame.shape[1] / 2) / scale, 1),
        "bottom_from_output_bottom": round((height - bottom) / scale, 1),
        "text_lines": [logical(b) for b in texts],
        "text_left_inset": [round((b[0] - left) / scale, 1) for b in texts],
        "fill_rgb": [int(v) for v in middle],
    }


def reference(args: argparse.Namespace) -> int:
    frames = sorted(args.frames.glob("*.png"))
    base = np.asarray(Image.open(frames[0]).convert("RGB"))
    shot = np.asarray(Image.open(args.frame).convert("RGB"))
    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / "measure.json").write_text(json.dumps(measure(shot, base, 1.0, (850, 1000)), indent=2) + "\n")
    shutil.copy(args.frame, args.out / "label.png")
    return 0


def capture(args: argparse.Namespace) -> int:
    from bxdesktop import Session, Stack
    from bxdesktop.kdl import Block, SessionConfig, native_plugin

    stack = Stack.discover(desktop="plugins")
    plugin = stack.shell_plugin("bingux-shell-window-tools")
    assert plugin is not None, "build the window tools and set BINGUX_SHELL_TARGET"
    shutil.rmtree(args.out, ignore_errors=True)
    config = SessionConfig(
        renderer=args.renderer,
        plugins=(
            Block("window-menu", switch=False),
            Block("alerts", switch=False),
            Block(
                "workspace-switcher",
                children=(
                    Block('workspace "one"', (("name", "Main"),)),
                    Block('workspace "two"', (("name", "Mail"),)),
                    Block('workspace "three"', (("name", "Chat"),)),
                ),
            ),
            native_plugin("window-tools", plugin),
        ),
    )
    session = Session(
        stack,
        args.out / "session",
        name="workspace-change",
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
        session.wait_until(
            lambda: len(session._gnoblin_json("workspace", "list").get("objects", [])) >= 3, 20, "three workspaces"
        )
        if args.scale != 1.0:
            output = session._objects("output")[0]["id"]
            session.gnoblinctl("output", "call", str(output), "apply", f"scale={args.scale:g}")
            session.relayout()
        time.sleep(2.0)
        base = session.capture().pixels
        session.key("Super_L", "2", settle=0.0)
        previous = None
        kept = None
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline:
            shot = session.capture().pixels
            box = card_box(shot, base, int(shot.shape[0] * 2 / 3))
            if box is not None and box == previous:
                kept = shot
                break
            previous = box
        assert kept is not None, "the label never held still"
        args.out.mkdir(parents=True, exist_ok=True)
        Image.fromarray(kept).save(args.out / "label.png")
        (args.out / "measure.json").write_text(json.dumps(measure(kept, base, args.scale), indent=2) + "\n")
    finally:
        session.stop()
    return 0


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--reference", action="store_true")
    parser.add_argument("--renderer", default="gles")
    parser.add_argument("--scheme", default=None)
    parser.add_argument("--scale", type=float, default=1.0)
    parser.add_argument("paths", nargs="+", type=Path)
    args = parser.parse_args()
    if args.reference:
        args.frames, args.frame, args.out = args.paths
        return reference(args)
    (args.out,) = args.paths
    return capture(args)


if __name__ == "__main__":
    raise SystemExit(main())
