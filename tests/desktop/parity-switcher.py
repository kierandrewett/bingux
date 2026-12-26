#!/usr/bin/env python3
"""Captures the switcher plugin in the states the QML reference set shows, for a side-by-side look (design/shell.md, "Testing").

    BINGUX_SHELL_TARGET=... GNOBLIN_PREFIX=... python3 parity-switcher.py OUT_DIR [--renderer gles] [--scheme dark]

It starts a session with only the switcher's two plugins on a 1920x1080 output (at each of the scales given), puts three terminals on
it that fill their windows with one colour each (a window's picture in the strip is then told by its colour), and writes the strip at
the first, second and third Tab, one step back, cancelled and let go of, and the frame bursts of its opening and closing. The names
follow the reference set (`31-switcher-first-step`, `anim-switcher-open/`, ...).
"""

from __future__ import annotations

import argparse
import shutil
import stat
import sys
import threading
import time
from collections.abc import Callable
from pathlib import Path

from bxdesktop import Session, Stack
from bxdesktop.kdl import SessionConfig, native_plugin
from PIL import Image

COLOURS = {"red": (230, 30, 30), "green": (30, 200, 60), "blue": (40, 70, 235)}

# What each window runs: it fills its terminal with the colour in /tmp/colour-NAME.
COLOUR_LOOP = r"""#!/bin/sh
name=$1
last=
printf '\033[?25l'
while :; do
    c=$(cat "/tmp/colour-$name" 2>/dev/null)
    if [ "$c" != "$last" ]; then
        last=$c
        printf '\033[48;2;%sm\033[2J\033[H' "$c"
    fi
    sleep 0.1
done
"""


# The sound meter (`BINGUX_AUDIO_METER`): once /tmp/play exists it reports one playing stream, of the application `blue`.
METER = r"""#!/bin/sh
while [ ! -e /tmp/play ]; do sleep 0.2; done
printf '[{"id":1,"properties":{"application.id":"blue","application.name":"Blue"}}]\n'
exec sleep 600
"""

NOTIFICATIONS = "org.freedesktop.Notifications"


def start(stack: Stack, out: Path, renderer: str, scale: float, name: str, scheme: str | None = None) -> Session:
    plugin = stack.shell_plugin("bingux-shell-switcher")
    assert plugin is not None, "build the switcher and set BINGUX_SHELL_TARGET"
    toasts = stack.shell_plugin("bingux-shell-notifications")
    assert toasts is not None, "build the notifications plugin and set BINGUX_SHELL_TARGET"
    config = SessionConfig(
        renderer=renderer,
        plugins=(native_plugin("switcher", plugin), native_plugin("bingux-notifications", toasts)),
    )
    session = Session(
        stack,
        out / f"session-{name}",
        name=name,
        desktop="plugins",
        config=config,
        services=(),
        env={"BINGUX_AUDIO_METER": "/tmp/bin/fake-meter"} | ({"BINGUX_COLOR_SCHEME": scheme} if scheme else {}),
    )
    session.start()
    meter = session.root / "tmp" / "bin" / "fake-meter"
    meter.parent.mkdir(parents=True, exist_ok=True)
    meter.write_text(METER)
    meter.chmod(0o755)
    session.wait_until(
        lambda: any(
            row["name"] == "switcher" and row["state"] == "running" for row in session._gnoblin_json("plugin", "list")
        ),
        30,
        "the switcher plugin",
    )
    output = session._objects("output")[0]["id"]
    session.gnoblinctl("output", "call", str(output), "apply", "mode=1920x1080@60.000", f"scale={scale}")
    session.relayout()
    time.sleep(1.0)
    loop = session.root / "tmp" / "bin" / "colour-loop"
    loop.write_text(COLOUR_LOOP)
    loop.chmod(loop.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    for window, rgb in COLOURS.items():
        (session.root / "tmp" / f"colour-{window}").write_text("%d;%d;%d" % rgb)
        # 16:9, the frame the QML draws for a window that reports no size: the strip's width follows the windows' aspect
        # (`WindowSwitcher.qml:245-252`), so windows of another shape make another width.
        session.launch(
            ["foot", "-T", window, "-a", window, "-w", "1280x720", "sh", "/tmp/bin/colour-loop", window], title=window
        )
        session.wait_until(
            lambda w=window: next((x for x in session.windows() if x["title"] == w and x.get("focused")), None),
            10,
            f"{window} to take focus",
        )
        time.sleep(1.0)
    return session


def save(session: Session, directory: Path, name: str) -> None:
    shot = session.settled()
    directory.mkdir(parents=True, exist_ok=True)
    Image.fromarray(shot.pixels).save(directory / f"{name}.png")


def burst(session: Session, directory: Path, frames: int, command: Callable[[], None]) -> None:
    """`frames` captures taken as fast as they go, started before `command` runs; named NNN_<epoch-ms>.png as the reference's are."""
    directory.mkdir(parents=True, exist_ok=True)

    def grab() -> None:
        for number in range(1, frames + 1):
            shot = session.capture()
            Image.fromarray(shot.pixels).save(directory / f"{number:03d}_{int(time.time() * 1000)}.png")

    grabber = threading.Thread(target=grab)
    grabber.start()
    time.sleep(0.15)
    command()
    grabber.join()


def tab(session: Session, backwards: bool = False) -> None:
    """Another Tab (Shift+Tab when `backwards`) with Alt still down."""
    if backwards:
        session.key_down("Shift_L", settle=0.05)
    session.key_tap("Tab")
    if backwards:
        session.key_up("Shift_L", settle=0.05)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--renderer", default="gles")
    parser.add_argument("--scales", default="1,2", help="comma separated output scales")
    parser.add_argument(
        "--scheme", default=None, help="BINGUX_COLOR_SCHEME to pin (default: none, so the session's own settings)"
    )
    args = parser.parse_args()
    stack = Stack.discover(desktop="plugins")
    shutil.rmtree(args.out, ignore_errors=True)
    for scale in (float(part) for part in args.scales.split(",")):
        label = f"scale-{scale:g}"
        directory = args.out / label
        session = start(stack, args.out, args.renderer, scale, label, args.scheme)
        try:
            save(session, directory, "30-desktop-3-windows")
            session.key_down("Alt_L")
            session.key_tap("Tab")
            time.sleep(1.5)
            save(session, directory, "31-switcher-first-step")
            tab(session)
            save(session, directory, "31-switcher-second-step")
            tab(session)
            save(session, directory, "31-switcher-third-step")
            tab(session, backwards=True)
            save(session, directory, "31-switcher-back-one")
            session.key_up("Alt_L", settle=0.5)
            save(session, directory, "31-switcher-released-focus-changed")
            session.key_down("Alt_L")
            session.key_tap("Tab")
            time.sleep(1.0)
            session.key_tap("Escape", settle=0.3)
            session.key_up("Alt_L", settle=0.3)
            save(session, directory, "31-switcher-cancelled")
            if scale == 1.0:
                # The sound badge and the notification badge on the blue window's card, and a press outside the strip.
                (session.root / "tmp" / "play").write_text("")
                session.run(
                    ["gdbus", "call", "--session", "--dest", NOTIFICATIONS, "--object-path", "/org/freedesktop/Notifications",
                     "--method", f"{NOTIFICATIONS}.Notify", "--", "blue", "0", "", "For blue", "", "@as []",
                     "{'urgency': <byte 1>, 'desktop-entry': <'blue'>}", "0"]
                )  # fmt: skip
                time.sleep(3.5)
                session.key_down("Alt_L")
                session.key_tap("Tab")
                time.sleep(1.5)
                save(session, directory, "x-switcher-badges-first-step")
                session.click(1700, 100, settle=0.8)
                save(session, directory, "x-switcher-after-outside-press")
                session.key_up("Alt_L", settle=0.5)
                burst(
                    session,
                    directory / "anim-switcher-open",
                    28,
                    lambda: (session.key_down("Alt_L"), session.key_tap("Tab")),
                )
                time.sleep(1.0)
                burst(session, directory / "anim-switcher-close", 24, lambda: session.key_up("Alt_L"))
        finally:
            session.stop()
    return 0


if __name__ == "__main__":
    sys.exit(main())
