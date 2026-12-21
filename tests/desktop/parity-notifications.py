#!/usr/bin/env python3
"""Captures the notifications plugin in the states the QML reference set shows, for a side-by-side look (design/shell.md, "Testing").

    BINGUX_SHELL_TARGET=... GNOBLIN_PREFIX=... python3 parity-notifications.py OUT_DIR [--renderer gles|software]

It starts a session with only the `notifications` plugin on a 1920x1080 output and sends the same notifications over the session bus
that the reference scripts sent with `notify-send`, then writes the states the reference calls `20-notification-1-toast`,
`20-notification-2-toasts`, `20-notification-3-toasts-with-actions-and-critical`, `20-notification-hover-pauses-expiry`,
`20-notification-hover-after-9s-still-visible`, `06-popup-notification-history-with-items` and `06-popup-notification-history`, and
the frame bursts `anim-notification-in/` and `anim-notification-stack-3-in/` (`NNN_<epoch-ms>.png`, as the reference harness names them).

The reference ran inside the whole QML shell, so its shots also hold the bar and the dock; this session holds the plugin alone.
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

BUS = "org.freedesktop.Notifications"
PATH = "/org/freedesktop/Notifications"

FILES = ("Files", "folder", "Download finished", "report.pdf (2.1 MB) was saved to Downloads")
CHAT = ("Chat", "dialog-information", "Grace Hopper", "The build is green again.")
MAIL = ("Mail", "mail-unread-symbolic", "Ada Lovelace", "Lunch at noon? I booked the table by the window.")
CALENDAR = ("Calendar", "appointment-soon", "Meeting in 5 minutes", "Design review, room 4")
TURING = ("Chat", "dialog-information", "Alan Turing", "Pushed the fix, please review.")
COPY = ("Files", "folder", "Copy complete", "3 files copied")


def start(stack: Stack, out: Path, renderer: str) -> Session:
    binary = stack.shell_binary("bingux-shell-notifications")
    config = SessionConfig(renderer=renderer, plugins=(program_plugin("notifications", binary),))
    session = Session(stack, out / "session", name="notifications", desktop="plugins", config=config, services=())
    session.start()
    session.wait_until(lambda: any(r["name"] == "notifications" and r["state"] == "running" for r in session._gnoblin_json("plugin", "list")), 30, "the plugin")
    session.wait_until(lambda: "gnoblin" in session.run(["gdbus", "call", "--session", "--dest", BUS, "--object-path", PATH, "--method", f"{BUS}.GetServerInformation"], check=False).stdout.lower(), 30, "the notification name")
    return session


def notify(session: Session, note: tuple[str, str, str, str], actions: tuple[str, ...] = (), urgency: int = 1, timeout: int = -1) -> None:
    app, icon, summary, body = note
    listing = "[" + ", ".join(f"'{a}'" for a in actions) + "]" if actions else "@as []"
    hints = f"{{'urgency': <byte {urgency}>}}"
    session.run(["gdbus", "call", "--session", "--dest", BUS, "--object-path", PATH, "--method", f"{BUS}.Notify", app, "0", icon, summary, body, listing, hints, str(timeout)])


def save(session: Session, directory: Path, name: str, settle: bool = False) -> None:
    shot = session.settled() if settle else session.capture()
    directory.mkdir(parents=True, exist_ok=True)
    Image.fromarray(shot.pixels).save(directory / f"{name}.png")


def burst(session: Session, directory: Path, frames: int, send) -> None:
    directory.mkdir(parents=True, exist_ok=True)
    send()
    for number in range(1, frames + 1):
        shot = session.capture()
        Image.fromarray(shot.pixels).save(directory / f"{number:03d}_{int(time.time() * 1000)}.png")


def clear(session: Session) -> None:
    session.move(1900, 1070)
    session.gnoblinctl("plugin", "call", "notifications::history", "open")
    time.sleep(1.0)
    session.click(1840, 140)  # "Clear all" is under the list
    session.key("Escape")
    time.sleep(1.0)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--renderer", default="gles")
    args = parser.parse_args()
    stack = Stack.discover(desktop="plugins")
    shutil.rmtree(args.out, ignore_errors=True)
    directory = args.out / ("gpu" if args.renderer != "software" else "flat")
    session = start(stack, args.out, args.renderer)
    try:
        session.move(1900, 1070)
        time.sleep(2)
        notify(session, FILES)
        time.sleep(1.6)
        save(session, directory, "20-notification-1-toast")
        time.sleep(6)
        notify(session, FILES)
        notify(session, CHAT)
        time.sleep(1.6)
        save(session, directory, "20-notification-2-toasts")
        time.sleep(6)
        notify(session, MAIL, ("reply", "Reply", "archive", "Archive"))
        notify(session, CALENDAR, urgency=2)
        notify(session, TURING)
        time.sleep(1.6)
        save(session, directory, "20-notification-3-toasts-with-actions-and-critical")
        session.move(1700, 110)
        time.sleep(1.2)
        save(session, directory, "20-notification-hover-pauses-expiry")
        time.sleep(9)
        save(session, directory, "20-notification-hover-after-9s-still-visible")
        session.move(1900, 1070)
        time.sleep(8)
        clear(session)

        # The history, empty and with the four messages the reference sent.
        session.gnoblinctl("plugin", "call", "notifications::history", "open")
        time.sleep(1.5)
        save(session, directory, "06-popup-notification-history", settle=True)
        session.key("Escape")
        time.sleep(1.0)
        for note, actions, urgency in ((FILES, (), 1), (MAIL, ("reply", "Reply", "archive", "Archive"), 1), (CALENDAR, (), 2), (COPY, (), 1)):
            notify(session, note, actions, urgency, timeout=0)
        time.sleep(1.0)
        session.gnoblinctl("plugin", "call", "notifications::history", "open")
        time.sleep(1.5)
        save(session, directory, "06-popup-notification-history-with-items", settle=True)
        session.key("Escape")
        time.sleep(1.0)
        clear(session)

        burst(session, directory / "anim-notification-in", 36, lambda: notify(session, FILES))
        time.sleep(8)
        notify(session, FILES)
        notify(session, CHAT)
        time.sleep(1.6)
        session.move(1700, 110)
        burst(session, directory / "anim-notification-stack-3-in", 30, lambda: notify(session, ("Mail", "mail-unread-symbolic", "New message", "Third toast arriving")))
    finally:
        session.stop()
    return 0


if __name__ == "__main__":
    sys.exit(main())
