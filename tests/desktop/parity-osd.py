#!/usr/bin/env python3
"""Captures the OSD plugin in the states the QML reference set shows, for a side-by-side look (design/shell.md, "Testing").

    BINGUX_SHELL_TARGET=... GNOBLIN_PREFIX=... python3 parity-osd.py OUT_DIR [--renderer gles] [--scheme default] [--scales 1,2]

It starts a session with only the `osd` plugin on a 1920x1080 output and asks for each card through the plugin's `osd::show`
export, writing the shots under OUT_DIR/<renderer>/scale-<n>/ with the reference set's names (`21-osd-volume-visible`,
`09-osd-brightness`, ...). At scale 1 it also writes the entrance bursts (`anim-osd-volume-in/NNN_<epoch-ms>.png`), a replacement
during the fade out, and two outputs. Further cards the reference set lacks follow the same naming with `x-` in front.

Unpinned, the plugin follows the session's desktop settings, as the QML does: a fresh session is on the default scheme, and the accent
is the one the reference drew. `--scheme dark` pins `BINGUX_COLOR_SCHEME=dark` (the dark scheme's accent, which reproduces the earlier
dark pairs) and `--scheme default` pins the default one. A burst is one grim loop inside the session, started before the card is asked
for, so the frames are as close together as grim manages.
"""

from __future__ import annotations

import argparse
import shutil
import time
from pathlib import Path

from bxdesktop import Session, Stack
from bxdesktop.kdl import SessionConfig, native_plugin
from PIL import Image

CARDS = {
    "21-osd-volume-visible": ("audio-volume-medium-symbolic", "Speakers", 0.63, 1.0),
    "21-osd-volume-muted-visible": ("audio-volume-muted-symbolic", "Speakers", 0.0, 1.0),
    "21-osd-mic-visible": ("microphone-sensitivity-medium-symbolic", "", 0.63, 1.0),
    "09-osd-brightness": ("display-brightness-symbolic", "", None, None),
    "x-osd-amplified": ("audio-volume-overamplified-symbolic", "Speakers", 1.25, 1.5),
    "x-osd-brightness": ("display-brightness-symbolic", "Brightness", None, None),
    "x-osd-unavailable": ("action-unavailable-symbolic", "Brightness", None, None),
    "x-osd-unavailable-bare": ("action-unavailable-symbolic", "", None, None),
    "x-osd-keyboard-brightness": ("keyboard-brightness-symbolic", "", None, None),
    "x-osd-mic-muted": ("microphone-sensitivity-muted-symbolic", "", 0.0, 1.0),
    "x-osd-status": ("touchpad-disabled-symbolic", "Touchpad", None, None),
    "x-osd-long-label": (
        "touchpad-disabled-symbolic",
        "A control whose name is far too long to fit on a card that is 360 pixels wide",
        None,
        None,
    ),
}


def start(
    stack, out: Path, renderer: str, scale: float, name: str, scheme: str | None = None, mode: str = "1920x1080@60.000"
) -> Session:
    binary = stack.shell_plugin("bingux-shell-osd")
    config = SessionConfig(renderer=renderer, plugins=(native_plugin("osd", binary),))
    env = {"BINGUX_COLOR_SCHEME": scheme} if scheme else {}
    session = Session(
        stack, out / f"session-{name}", name=name, desktop="plugins", config=config, services=(), home_files={}, env=env
    )
    session.start()
    session.wait_until(
        lambda: any(r["name"] == "osd" and r["state"] == "running" for r in session._gnoblin_json("plugin", "list")),
        30,
        "the plugin",
    )
    output = session._objects("output")[0]["id"]
    session.gnoblinctl("output", "call", str(output), "apply", f"mode={mode}", f"scale={scale}")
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


def burst(session: Session, directory: Path, frames: int, trigger=None) -> None:
    """`frames` shots from one grim loop in the session, named `NNN_<epoch-ms>` as the reference bursts are. The loop starts
    first; `trigger` runs half a second later, and its start time is written to `trigger.txt` (epoch ms)."""
    directory.mkdir(parents=True, exist_ok=True)
    staged = session.root / "tmp" / "burst"
    shutil.rmtree(staged, ignore_errors=True)
    staged.mkdir(parents=True)
    loop = session.spawn(
        [
            "sh",
            "-c",
            f"i=0; while [ $i -lt {frames} ]; do i=$((i+1)); grim /tmp/burst/$(printf %03d $i)_$(date +%s%3N).png; done",
        ],
        name="burst",
    )
    if trigger is not None:
        time.sleep(0.5)
        (directory / "trigger.txt").write_text(f"{int(time.time() * 1000)}\n")
        trigger()
    loop.process.wait(timeout=180)
    for frame in sorted(staged.glob("*.png")):
        shutil.copy(frame, directory / frame.name)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--renderer", default="gles")
    parser.add_argument(
        "--scheme",
        default=None,
        help="BINGUX_COLOR_SCHEME to pin for the session (default: none, so the session's own settings)",
    )
    parser.add_argument("--scales", default="1,1.25,1.5,2")
    parser.add_argument("--no-two-outputs", action="store_true")
    parser.add_argument(
        "--mode",
        default="1920x1080@60.000",
        help="the output's mode; a width under 392 narrows the card (`OsdCard.qml:71`: the output's width less 2 x 16)",
    )
    parser.add_argument(
        "--only", default=None, help="comma-separated card names: only those, once each, and no bursts or second output"
    )
    args = parser.parse_args()
    scales = tuple(float(value) for value in args.scales.split(","))
    stack = Stack.discover(desktop="plugins")
    root = args.out / args.renderer
    shutil.rmtree(root, ignore_errors=True)

    only = tuple(args.only.split(",")) if args.only else ()
    for scale in scales:
        session = start(stack, root, args.renderer, scale, f"scale-{scale:g}", args.scheme, args.mode)
        directory = root / f"scale-{scale:g}"
        try:
            # The first card of a session takes the plugin's cold start (fonts, first paint), which on a busy machine is longer
            # than the 0.6 s a shot waits: a card is shown once and let go before the shots, so none of them is the first.
            show(session, "x-osd-status")
            time.sleep(4.0)
            for key in only or (CARDS if scale == 1.0 else ("21-osd-volume-visible",)):
                show(session, key)
                time.sleep(0.6)
                save(session, directory, key)
                time.sleep(2.2)
            if scale == 1.0 and not only:
                for key, name in (
                    ("21-osd-volume-visible", "anim-osd-volume-in"),
                    ("09-osd-brightness", "anim-osd-brightness-in"),
                    ("21-osd-mic-visible", "anim-osd-mic-in"),
                ):
                    time.sleep(2.0)
                    burst(session, directory / name, 30, lambda key=key: show(session, key))
                # Two records in sequence: the bar and the number move from the first level to the second.
                time.sleep(2.0)
                session.gnoblinctl("plugin", "call", "osd::show", "audio-volume-low-symbolic", "Speakers", "0.2", "1.0")
                time.sleep(0.7)
                burst(
                    session,
                    directory / "x-anim-osd-level-change",
                    20,
                    lambda: session.gnoblinctl(
                        "plugin", "call", "osd::show", "audio-volume-high-symbolic", "Speakers", "0.9", "1.0"
                    ),
                )
                # The expiry: the card, 1.5 s on show, then the fade.
                time.sleep(2.5)
                burst(session, directory / "x-anim-osd-expiry", 40, lambda: show(session, "21-osd-volume-visible"))
                # A record during the fade out: 60 ms into the fade the next card is asked for.
                time.sleep(2.5)

                def replace() -> None:
                    show(session, "21-osd-volume-visible")
                    time.sleep(1.5 + 0.06)
                    show(session, "21-osd-mic-visible")

                burst(session, directory / "x-anim-osd-replace-during-fade", 30, replace)
        finally:
            session.stop()

    if args.no_two_outputs or only:
        return 0
    session = start(stack, root, args.renderer, 1.0, "two-outputs", args.scheme)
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
