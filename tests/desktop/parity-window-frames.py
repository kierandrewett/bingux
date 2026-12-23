#!/usr/bin/env python3
"""Puts the titlebar of a bingux-ui window beside the frame the `window-frames` plugin draws on a terminal, for a side-by-side look
and a number (design/surfaces/window-frames.md, "Parity").

    BINGUX_SHELL_TARGET=... GNOBLIN_PREFIX=... python3 parity-window-frames.py OUT_DIR [--app PATH] [--renderer gles]

For each colour scheme (dark, light) and each output scale (1, 2) it starts a session with only the plugin on, opens a bingux-ui
program (`--app`: the `title_only` example of `crates/ui`, a window whose header is `HeaderBar::new(title).slim(true)` with the
window buttons and nothing else) and a foot terminal titled as the program is, one over the other at the same width and x, and
writes, for each state:

    compare-<scheme>-<scale>x-<state>.png   the program's bar over the frame's bar, with a 6 px gap
    index.md                                every picture, and how far the two bars are from each other (mean and largest difference
                                            of a channel over the bar's fill and over the window buttons, in screenshot pixels)

The states are: at rest, the pointer over close, close held down, the pointer over maximise, and the terminal without the keyboard.
The pointer cannot be on both bars at once, so a state is two captures: the program's bar with the pointer on its button, and the
terminal's frame with the pointer on its own.

The program's bar is the reference. A number far from zero over the fill or the buttons is a difference to look at. The titles are
the same text, so they differ only where the two bars lay a title out differently (the bar of a program that has a sidebar or a
switcher holds more than a title).
"""

from __future__ import annotations

import argparse
import json
import shutil
import sys
import time
from pathlib import Path

import numpy as np
from bxdesktop import Session, Stack
from bxdesktop.kdl import Block, SessionConfig, native_plugin
from PIL import Image

FRAME = 33
# The example's window is wider than a bingux-ui window can be and still read as a phone's (`NARROW_BELOW`, 740 px), so it draws the
# desktop's regular density, which is what every frame is.
WIDTH = 760
HEIGHT = 420
STATES = ("rest", "hover-close", "held-close", "hover-maximise", "terminal-without-the-keyboard")


def plugin_running(session: Session) -> bool:
    return any(
        row["name"] == "bingux-window-frames" and row["state"] == "running"
        for row in session._gnoblin_json("plugin", "list")
    )


def status(session: Session) -> dict:
    answer = session.gnoblinctl("--json", "plugin", "call", "window-frames::status").strip()
    value = json.loads(answer)
    if isinstance(value, dict):
        value = next((inner for inner in value.values() if isinstance(inner, str)), answer)
    return json.loads(value) if isinstance(value, str) else value


def start(stack: Stack, out: Path, renderer: str, scheme: str, scale: float) -> Session:
    plugin = stack.shell_plugin("bingux-shell-window-frames")
    if plugin is None:
        raise SystemExit("bingux-shell-window-frames is not built: cargo build -p bingux-shell-window-frames in shell/")
    config = SessionConfig(
        renderer=renderer,
        plugins=(Block("window-frames", switch=False), native_plugin("bingux-window-frames", plugin)),
    )
    name = f"{scheme}-{scale:g}x"
    session = Session(
        stack,
        out / f"session-{name}",
        name=name,
        desktop="plugins",
        config=config,
        services=(),
        env={"BINGUX_COLOR_SCHEME": scheme, "BINGUX_ACCENT": "blue", "BINGUX_REDUCED_MOTION": "1"},
    )
    session.start()
    session.wait_until(lambda: plugin_running(session), 30, "the plugin")
    output = session._objects("output")[0]["id"]
    # At scale 2 the output has twice the pixels, so the logical desktop is the same size at both scales.
    mode = "3840x2160@60.000" if scale == 2 else "1920x1080@60.000"
    session.gnoblinctl("output", "call", str(output), "apply", f"mode={mode}", f"scale={scale:g}")
    session.relayout()
    time.sleep(1.0)
    return session


def window_of(session: Session, client) -> dict:
    return next(window for window in session.windows() if window["id"] == client.window["id"])


def add_rules(session: Session, rules: tuple[tuple[str, str | None, int, int], ...]) -> None:
    """Window rules that open a window (the app `app_id`, or every window when it is None) at the top left corner (x, y) of its
    frame, WIDTH x HEIGHT."""
    config = session.root / "home" / ".config" / "gnoblin" / "config.kdl"
    lines = ["window-rules {"]
    for name, app_id, x, y in rules:
        lines.append(f'    rule "{name}" {{')
        if app_id is not None:
            lines.append(f'        match app-id="{app_id}"')
        lines += [f"        position {x} {y}", f"        size {WIDTH} {HEIGHT}", "    }"]
    lines.append("}")
    config.write_text(config.read_text() + "\n" + "\n".join(lines) + "\n")
    session.gnoblinctl("config", "reload")
    time.sleep(0.8)


def crop(shot, scale: float, x: float, y: float) -> np.ndarray:
    """The bar's `FRAME` logical rows (the header and its hairline) from (x, y), WIDTH wide, as the screenshot has them."""
    left, top = round(x * scale), round(y * scale)
    return shot.pixels[top : top + round(FRAME * scale), left : left + round(WIDTH * scale), :3]


def difference(reference: np.ndarray, framed: np.ndarray, scale: float) -> dict:
    spread = np.abs(reference.astype(int) - framed.astype(int)).max(axis=2)
    fill = spread[:, round(8 * scale) : round(60 * scale)]
    title = spread[:, round((WIDTH / 2 - 80) * scale) : round((WIDTH / 2 + 80) * scale)]
    buttons = spread[:, round((WIDTH - 100) * scale) :]
    return {
        "fill_mean": float(fill.mean()),
        "fill_max": int(fill.max()),
        "title_mean": float(title.mean()),
        "title_max": int(title.max()),
        "buttons_mean": float(buttons.mean()),
        "buttons_max": int(buttons.max()),
        "whole_max": int(spread.max()),
    }


def one_scheme(stack: Stack, args, app_binary: Path, scheme: str, scale: float, rows: list) -> None:
    session = start(stack, args.out, args.renderer, scheme, scale)
    try:
        # A window request through `gnoblinctl` is refused while a plugin holds the tree, so rules put the two windows where the
        # comparison wants them: every window at the top, the terminal below it with its frame under the program's window.
        add_rules(session, (("everything", None, 100, 60), ("terminal", "frame", 100, 60 + HEIGHT + 40)))
        app = session.launch([str(app_binary)], timeout=60)
        title = app.window.get("title") or "Terminal"
        # The program opens a window and then the one it keeps, with another id: find its window by its app id once it has settled.
        time.sleep(1.5)
        above = next(window for window in session.windows() if window["app_id"] == app.window["app_id"])
        terminal = session.launch(
            ["foot", "-T", title, "-a", "frame", "-W", "60x20", "-o", "resize-by-cells=no", "sleep", "600"], title=title
        )
        time.sleep(0.8)
        below = window_of(session, terminal)
        session.wait_until(
            lambda: any(f["app_id"] == terminal.window["app_id"] for f in status(session)["frames"]) or None,
            10,
            "a frame",
        )
        frame = next(f for f in status(session)["frames"] if f["app_id"] == terminal.window["app_id"])

        def on_frame(at: int) -> tuple[int, int]:
            button = frame["buttons"][at]
            return (
                int(below["x"] + button["x"] + button["width"] / 2),
                int(below["y"] - FRAME + button["y"] + button["height"] / 2),
            )

        def on_app(at: int) -> tuple[int, int]:
            # The controls sit on the same insets from the bar's right edge in both bars.
            x, y = on_frame(at)
            return int(above["x"] + (x - below["x"])), int(above["y"] + (y - (below["y"] - FRAME)))

        label = f"{scheme.removeprefix('prefer-')}-{scale:g}x"

        def keep(state: str, reference: np.ndarray, framed: np.ndarray) -> None:
            name = f"compare-{label}-{state}.png"
            gap = np.zeros((6, reference.shape[1], 3), dtype=np.uint8)
            Image.fromarray(np.concatenate([reference, gap, framed], axis=0)).save(args.out / name)
            rows.append((name, difference(reference, framed, scale)))

        # Both windows have the keyboard in turn: the bar of the one that has it is the one to compare.
        for state, (at, held) in {
            "rest": (None, False),
            "hover-close": (2, False),
            "held-close": (2, True),
            "hover-maximise": (1, False),
        }.items():
            session.click(above["x"] + 300, above["y"] + 200, settle=0.5)
            if at is not None:
                session.move(*on_app(at))
                if held:
                    session.press("left")
            else:
                session.move(5, 5)
            time.sleep(0.4)
            reference = crop(session.settled(), scale, above["x"], above["y"])
            if held:
                # Let go away from the button, so the program is not closed (a release over the button it was pressed on is a click).
                session.move(above["x"] + 300, above["y"] + 200, settle=0.2)
                session.release("left", settle=0.3)
            session.click(below["x"] + 300, below["y"] + 100, settle=0.5)
            if at is not None:
                session.move(*on_frame(at))
                if held:
                    session.press("left")
            else:
                session.move(5, 5)
            time.sleep(0.4)
            framed = crop(session.settled(), scale, below["x"], below["y"] - FRAME)
            keep(state, reference, framed)
            if held:
                # Let go away from the button, so nothing is closed.
                session.move(below["x"] + 300, below["y"] + 200, settle=0.2)
                session.release("left", settle=0.3)
        # The terminal without the keyboard: the program takes it.
        session.click(above["x"] + 300, above["y"] + 200, settle=0.8)
        session.move(5, 5)
        shot = session.settled()
        keep(
            "terminal-without-the-keyboard",
            crop(shot, scale, above["x"], above["y"]),
            crop(shot, scale, below["x"], below["y"] - FRAME),
        )
    finally:
        session.stop()


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--app", type=Path)
    parser.add_argument("--renderer", default="gles")
    args = parser.parse_args()
    stack = Stack.discover(desktop="plugins")
    app_binary = args.app
    if app_binary is None and stack.shell_target is not None:
        # `cargo build --release --example title_only` in crates/ui, with the same target directory as the plugin's build.
        app_binary = next(
            (c for p in ("release", "debug") if (c := stack.shell_target / p / "examples" / "title_only").is_file()),
            None,
        )
    if app_binary is None:
        raise SystemExit(
            "no bingux-ui program to compare with: `cargo build --example title_only` in crates/ui, or give --app PATH"
        )
    shutil.rmtree(args.out, ignore_errors=True)
    args.out.mkdir(parents=True)
    rows: list[tuple[str, dict]] = []
    for scheme in ("prefer-dark", "prefer-light"):
        for scale in (1.0, 2.0):
            one_scheme(stack, args, app_binary, scheme, scale, rows)
    lines = [
        "# Window frames parity",
        "",
        f"The bar of `{app_binary.name}` (top of each picture) and the frame the plugin draws on a terminal (below it), "
        f"renderer `{args.renderer}`.",
        "Differences are of one channel, 0 to 255, over the bar's fill (x 8 to 60 logical px), over the title (the middle 160 px), over "
        "the window buttons (the last 100 px) and over the whole bar.",
        "",
        "| Picture | Fill mean | Fill max | Title mean | Title max | Buttons mean | Buttons max | Whole max |",
        "| --- | --- | --- | --- | --- | --- | --- | --- |",
    ]
    for name, numbers in rows:
        lines.append(
            f"| ![{name}]({name}) `{name}` | {numbers['fill_mean']:.2f} | {numbers['fill_max']} | "
            f"{numbers['title_mean']:.2f} | {numbers['title_max']} | "
            f"{numbers['buttons_mean']:.2f} | {numbers['buttons_max']} | {numbers['whole_max']} |"
        )
    (args.out / "index.md").write_text("\n".join(lines) + "\n")
    print((args.out / "index.md").read_text())
    return 0


if __name__ == "__main__":
    sys.exit(main())
