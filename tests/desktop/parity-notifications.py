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
from bxdesktop.kdl import SessionConfig, native_plugin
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
    binary = stack.shell_plugin("bingux-shell-notifications")
    config = SessionConfig(
        renderer=renderer,
        plugins=(native_plugin("bingux-notifications", binary),),
    )
    session = Session(stack, out / "session", name="notifications", desktop="plugins", config=config, services=())
    session.start()
    session.wait_until(
        lambda: any(
            r["name"] == "bingux-notifications" and r["state"] == "running"
            for r in session._gnoblin_json("plugin", "list")
        ),
        30,
        "the plugin",
    )
    output = session._objects("output")[0]["id"]
    session.gnoblinctl("output", "call", str(output), "apply", "mode=1920x1080@60.000", "scale=1")
    session.relayout()
    time.sleep(1.0)
    session.wait_until(
        lambda: (
            "gnoblin"
            in session.run(
                [
                    "gdbus",
                    "call",
                    "--session",
                    "--dest",
                    BUS,
                    "--object-path",
                    PATH,
                    "--method",
                    f"{BUS}.GetServerInformation",
                ],
                check=False,
            ).stdout.lower()
        ),
        30,
        "the notification name",
    )
    return session


def notify(
    session: Session,
    note: tuple[str, str, str, str],
    actions: tuple[str, ...] = (),
    urgency: int = 1,
    timeout: int = -1,
) -> None:
    app, icon, summary, body = note
    listing = "[" + ", ".join(f"'{a}'" for a in actions) + "]" if actions else "@as []"
    hints = f"{{'urgency': <byte {urgency}>}}"
    session.run(
        [
            "gdbus",
            "call",
            "--session",
            "--dest",
            BUS,
            "--object-path",
            PATH,
            "--method",
            f"{BUS}.Notify",
            "--",
            app,
            "0",
            icon,
            summary,
            body,
            listing,
            hints,
            str(timeout),
        ]
    )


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


def runs(shot: Image.Image, base: Image.Image, minimum: int = 20) -> list[tuple[int, int, int, int]]:
    """The boxes of what is drawn in the right 440 px that is not in `base`: runs of rows with changed pixels."""
    import numpy as np

    left = 1480
    a = np.asarray(shot.convert("RGB"), dtype=np.int16)[:, left:]
    b = np.asarray(base.convert("RGB"), dtype=np.int16)[:, left:]
    mask = np.abs(a - b).max(axis=2) > 18
    rows = mask.sum(axis=1) > 20
    found, top = [], None
    for y, on in enumerate([*rows, False]):
        if on and top is None:
            top = y
        elif not on and top is not None:
            if y - top >= minimum:
                columns = np.nonzero(mask[top:y].sum(axis=0) > 3)[0]
                found.append((left + int(columns.min()), top, left + int(columns.max()) + 1, y))
            top = None
    return found


def clear(session: Session, base: Image.Image) -> None:
    """Opens the history, clicks "Clear all" (the last thing under the cards, found from the picture) and closes it."""
    session.move(1900, 1070)
    session.gnoblinctl("plugin", "call", "notifications::history", "open")
    time.sleep(1.2)
    shot = Image.fromarray(session.capture().pixels)
    found = runs(shot, base)
    if found:
        button = found[-1]
        session.click((button[0] + button[2]) // 2, (button[1] + button[3]) // 2)
    session.key("Escape")
    time.sleep(1.0)


CROP = (1380, 0, 1920, 620)  # the top right: toasts and the history, without the bar's left or the dock
STATES = (
    "20-notification-1-toast",
    "20-notification-2-toasts",
    "20-notification-3-toasts-with-actions-and-critical",
    "20-notification-hover-pauses-expiry",
    "20-notification-hover-after-9s-still-visible",
    "06-popup-notification-history-with-items",
    "06-popup-notification-history",
    "06-popup-notification-history-expired-buttons",
)
BURSTS = ("anim-notification-in", "anim-notification-stack-3-in")


def labelled(image: Image.Image, text: str) -> Image.Image:
    from PIL import ImageDraw

    canvas = Image.new("RGB", (image.width, image.height + 18), (24, 24, 24))
    canvas.paste(image, (0, 18))
    ImageDraw.Draw(canvas).text((4, 3), text, fill=(230, 230, 230))
    return canvas


def pair(reference: Path, ours: Path, target: Path) -> None:
    """The reference shot and ours side by side, cropped to the top right."""
    a = Image.open(reference).convert("RGB").crop(CROP)
    b = Image.open(ours).convert("RGB").crop(CROP)
    a, b = labelled(a, "reference (QML)"), labelled(b, "plugin")
    sheet = Image.new("RGB", (a.width + b.width + 8, a.height), (60, 60, 60))
    sheet.paste(a, (0, 0))
    sheet.paste(b, (a.width + 8, 0))
    target.parent.mkdir(parents=True, exist_ok=True)
    sheet.save(target)


def pairs(reference: Path, ours: Path, out: Path) -> list[str]:
    """Writes a pair for every state and a sheet of every fifth frame of each burst; returns the names written."""
    done = []
    for name in STATES:
        if (reference / f"{name}.png").exists() and (ours / f"{name}.png").exists():
            pair(reference / f"{name}.png", ours / f"{name}.png", out / f"{name}.png")
            done.append(f"{name}.png")
    for name in BURSTS:
        ref_frames = sorted((reference / name).glob("*.png"))
        our_frames = sorted((ours / name).glob("*.png"))
        count = min(len(ref_frames), len(our_frames))
        for number in range(0, count, 5):
            pair(ref_frames[number], our_frames[number], out / name / f"{number + 1:03d}.png")
        if count:
            done.append(f"{name}/ ({len(range(0, count, 5))} pairs)")
    return done


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--renderer", default="gles")
    parser.add_argument(
        "--reference",
        type=Path,
        help="the reference set (~/.cache/bingux-shell-port/reference/gpu): also write side-by-side pairs",
    )
    args = parser.parse_args()
    stack = Stack.discover(desktop="plugins")
    shutil.rmtree(args.out, ignore_errors=True)
    directory = args.out / ("gpu" if args.renderer != "software" else "flat")
    session = start(stack, args.out, args.renderer)
    try:
        session.move(1900, 1070)
        time.sleep(2)
        empty = Image.fromarray(session.capture().pixels)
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
        clear(session, empty)

        # The history, empty and with the four messages the reference sent.
        session.gnoblinctl("plugin", "call", "notifications::history", "open")
        time.sleep(1.5)
        save(session, directory, "06-popup-notification-history", settle=True)
        session.key("Escape")
        time.sleep(1.0)
        for note, actions, urgency in (
            (FILES, (), 1),
            (MAIL, ("reply", "Reply", "archive", "Archive"), 1),
            (CALENDAR, (), 2),
            (COPY, (), 1),
        ):
            notify(session, note, actions, urgency, timeout=0)
        time.sleep(1.0)
        session.gnoblinctl("plugin", "call", "notifications::history", "open")
        time.sleep(1.5)
        save(session, directory, "06-popup-notification-history-with-items", settle=True)
        session.key("Escape")
        time.sleep(1.0)
        clear(session, empty)

        # A notification with buttons that expired before the history opened keeps its buttons there (`x-` shot: the reference set
        # has none; `u2b-c.sh` of the reference session took the same thing with notify-send).
        notify(
            session,
            ("notify-send", "dialog-information", "Expired one", "Has buttons"),
            ("yes", "Yes", "no", "No"),
            1,
            timeout=1500,
        )
        time.sleep(5)
        session.gnoblinctl("plugin", "call", "notifications::history", "open")
        time.sleep(1.5)
        save(session, directory, "06-popup-notification-history-expired-buttons", settle=True)
        session.key("Escape")
        time.sleep(1.0)
        clear(session, empty)

        burst(session, directory / "anim-notification-in", 36, lambda: notify(session, FILES))
        time.sleep(8)
        notify(session, FILES)
        notify(session, CHAT)
        time.sleep(1.6)
        session.move(1700, 110)
        burst(
            session,
            directory / "anim-notification-stack-3-in",
            30,
            lambda: notify(session, ("Mail", "mail-unread-symbolic", "New message", "Third toast arriving")),
        )
    finally:
        session.stop()
    if args.reference:
        for name in pairs(args.reference, directory, args.out / "pairs" / directory.name):
            print("pair", name)
    return 0


if __name__ == "__main__":
    sys.exit(main())
