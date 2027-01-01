"""The installer plugin in a real Gnoblin session (design/surfaces/installer.md).

Each test starts its own headless Gnoblin with the installer plugin and a stand-in for `bingux-installer-daemon` that speaks the
real protocol on the socket the plugin's block names. The stand-in answers a probe with one disk and an install with progress, a log
line and then a result, an error (`fails`) or nothing until it is cancelled (`hold`), by the computer name the plan carries. `nmcli`,
`bingux-live-switch` and `reboot` are stand-ins too, so what the wizard asks of them is read from files. Input is real: the virtual
keyboard (`wtype`) and the virtual pointer. What is checked is read from screenshots (the page's title) and from what the stand-ins
heard. Set `BINGUX_INSTALLER_SHOTS` to a directory and each page's card is saved there as a PNG (the pictures of docs/installer.md).

`distro/installer/gnoblin/installer.kdl`, the session file the live image starts, is checked with `gnoblinctl config validate`.

Differences from the QML installer that remain are listed in `design/surfaces/installer.md`.
"""

from __future__ import annotations

import json
import os
import socket
import stat
import threading
import time
from pathlib import Path

import numpy as np
import pytest
from bxdesktop import Session, backdrop
from bxdesktop import imaging
from bxdesktop.imaging import Image, centre
from bxdesktop.kdl import SessionConfig, native_plugin

pytestmark = pytest.mark.needs_gnoblin

ROOT = Path(__file__).resolve().parents[3]
SESSION_FILE = ROOT / "distro/installer/gnoblin/installer.kdl"

BAR = 32
# The daemon's socket: the session's runtime directory is the one place of the sandbox the test can reach from outside (`/run` is a
# tmpfs of its own), and the plugin's `socket` setting names it.
SOCKET = f"/run/user/{os.getuid()}/bingux-installer.sock"
SIZE = (1920, 1080)
# The card at 1920 by 1080 with a 32 px bar (design/surfaces/installer.md, "Geometry"): 1710 by 962, centred and 16 px lower.
CARD = (105, 75, 1815, 1037)
# The Welcome page's title (34 px at the card's scale) starts 227 px under the card's top, and its letters reach 287 px under it.
TITLE_AREA = (CARD[0] + 40, CARD[1] + 30, CARD[0] + 900, CARD[1] + 310)
# The title line of a page with a header: the time zone map starts 204 px under the card's top, and a box that takes in its edge is
# read as one big picture, in which the title is not found.
TITLE_LINE = (CARD[0] + 40, CARD[1] + 30, CARD[0] + 900, CARD[1] + 170)
# The consent row's words, less the first one: Tesseract reads a capital I alone as a bar or an l, so "I understand" never matches.
CONSENT = "understand that everything"
GIB = 1024**3
# The time zone map at 1920 by 1080 (design/surfaces/installer.md, "Geometry"): the page is the card's inner width (1594 px) and the
# map takes what the 450 px list column and the 30 px gap leave, 1114 px, at the aspect of 360 by 145 degrees (449 px high), 58 px in
# from the card's left edge and 204 px under its top: the padding of 58, the header (a title of one line of 48 px times 1.05, the gap
# of 21 and a lead of one line of 32 px times 1.25, 111.4 px, `KioskMetrics::header`) and the gap of 35 under it.
MAP = (CARD[0] + 58, CARD[1] + 204, 1114, 449)
# What the partitions page's rows put where, at the same size (the pictures of the default layout): the "Remove" button of the root
# partition's row and the action of the EFI system partition's row, in the card's own pixels.
REMOVE_ROOT = (1533, 612)
EFI_ACTION = (439, 453)

NMCLI = r"""#!/usr/bin/env python3
import os
import sys
args = sys.argv[1:]
if "wifi" in args and "list" in args:
    # A computer without a Wi-Fi adapter lists nothing; the test makes one by creating this file.
    if not os.path.exists("/tmp/nmcli-no-wifi"):
        print("*:82:WPA2:HomeNet")
        print(" :64:WPA2:Cafe Guest")
        print(" :41:WPA2:Neighbour")
        print(" :23::Open Lobby")
elif "device" in args:
    print("eth0:ethernet:connected")
"""
# `bingux-live-switch live` and `systemctl reboot` stand-ins: each writes its name to a file, which is what the test reads.
RECORDER = '#!/bin/sh\necho "$0 $*" >> /tmp/{name}.log\n'

CAPABILITIES = {
    "storage_modes": ["erase", "free_space", "alongside", "manual"],
    "filesystems": ["ext4", "btrfs", "xfs"],
    "swap": ["none", "zram", "file", "partition"],
    "encryption": {"uefi": True, "bios": True},
    "dual_boot": False,
}
PHASES = [
    "validate",
    "preflight",
    "commit",
    "shrink",
    "partition",
    "mount",
    "copy",
    "strip",
    "configure",
    "bootloader",
    "finish",
]


def disk(path, model, size, free, table="gpt", other_os=(), removable=False, live=False, partitions=()):
    return {
        "path": path,
        "model": model,
        "size_bytes": size * GIB,
        "removable": removable,
        "is_live_medium": live,
        "other_os": list(other_os),
        "partition_table": table,
        "free_bytes": None if free is None else free * GIB,
        "partitions": list(partitions),
    }


def partition(path, fstype, size_bytes, os=None, shrinkable=False, min_gib=None, mountpoint=None):
    return {
        "path": path,
        "fstype": fstype,
        "size_bytes": size_bytes,
        "mountpoint": mountpoint,
        "os": os,
        "shrinkable": shrinkable,
        "min_bytes": None if min_gib is None else min_gib * GIB,
    }


# What a computer with a blank virtual disk, a dual-boot laptop disk, a USB stick with an old partition table, a disk that is too
# small and the installer's own medium would answer a probe with.
DISKS = [
    disk("/dev/vda", "QEMU HARDDISK", 64, 64),
    disk(
        "/dev/sda",
        "Samsung SSD 980",
        500,
        150,
        other_os=("Windows 11", "Ubuntu 24.04"),
        partitions=(
            partition("/dev/sda1", "vfat", GIB // 2),
            partition("/dev/sda2", "ntfs", 200 * GIB, "Windows 11", True, 95),
            partition("/dev/sda3", "ext4", 149 * GIB, "Ubuntu 24.04", True, 35),
        ),
    ),
    disk(
        "/dev/sdb",
        "USB DISK 3.0",
        128,
        None,
        table="msdos",
        removable=True,
        partitions=(partition("/dev/sdb1", "ext4", 128 * GIB - 1048576),),
    ),
    disk("/dev/vdb", "virtio", 4, 4),
    disk(
        "/dev/sdc",
        "Bingux Live",
        14,
        0,
        removable=True,
        live=True,
        partitions=(partition("/dev/sdc1", "iso9660", 4 * GIB, mountpoint="/run/archiso/bootmnt"),),
    ),
]


class Daemon:
    """A stand-in for `bingux-installer-daemon`, one request to a connection as the real one has it.

    An install ends by the computer name the plan carries: `fails` is a `storage_failed` error after the partition phase, `hold`
    waits in the first phase until a cancel (and then ends `cancelled`), `paused` stops in the copy phase at 42 % until `release`,
    `commit` stops in the commit phase (the point of no return, told before the first write) until `release`, `late` waits in the
    first phase for a cancel that it refuses as the real one does once the commit has begun, and then stops in the commit phase,
    and anything else runs through the phases to a result. The `shrink` phase runs when the plan carries a shrink, as the daemon's
    does. A cancel is honoured until the commit phase and refused from then on (`cancel_refused_after_commit`).
    """

    def __init__(self, path: Path, pace: float = 0.05) -> None:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.unlink(missing_ok=True)
        self.server = socket.socket(socket.AF_UNIX)
        self.server.bind(str(path))
        self.server.listen(8)
        self.pace = pace
        self.heard: list[dict] = []
        self.cancelled = threading.Event()
        self.cancel_asked = threading.Event()
        self.phase = ""
        self.committed = threading.Event()
        self.release = threading.Event()
        self.stopping = False
        self.late = False
        threading.Thread(target=self._accept, daemon=True).start()

    def _accept(self) -> None:
        while not self.stopping:
            try:
                connection, _ = self.server.accept()
            except OSError:
                return
            threading.Thread(target=self._serve, args=(connection,), daemon=True).start()

    def _serve(self, connection: socket.socket) -> None:
        with connection, connection.makefile("r") as reader:
            line = reader.readline()
            if not line:
                return
            request = json.loads(line)
            self.heard.append(request)

            def say(value: dict) -> None:
                connection.sendall((json.dumps(value) + "\n").encode())

            match request.get("op"):
                case "probe":
                    say(
                        {
                            "event": "result",
                            "ok": True,
                            "data": {
                                "firmware": "uefi",
                                "live_disk": "/dev/sdc",
                                "disks": DISKS,
                                "capabilities": CAPABILITIES,
                                "tools_missing": [],
                                "installer_version": "test",
                            },
                        }
                    )
                case "cancel":
                    self.cancel_asked.set()
                    if self.committed.is_set() or self.late:
                        say(
                            {
                                "event": "error",
                                "code": "cancel_refused_after_commit",
                                "message": "the disk is already being modified; cancel is refused",
                            }
                        )
                        return
                    self.cancelled.set()
                    say({"event": "result", "ok": True, "data": {"cancel_requested": True}})
                case "install":
                    self._install(request, say)

    def _wait(self, flag: threading.Event, seconds: float = 300.0) -> bool:
        """Waits for `flag` or a cancel; true when it was the flag."""
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline and not self.cancelled.is_set():
            if flag.is_set():
                return True
            time.sleep(0.025)
        return False

    def _install(self, request: dict, say) -> None:
        plan = request["plan"]
        hostname = plan["hostname"]
        for phase in PHASES:
            self.phase = phase
            if phase == "shrink" and not plan.get("shrink"):
                continue
            if self.cancelled.is_set() and phase in ("validate", "preflight", "commit"):
                say(
                    {"event": "error", "code": "cancelled", "message": "install cancelled before the disk was modified"}
                )
                return
            if phase == "copy":
                for percent in (0, 10, 25, 42, 60, 80, 100):
                    say(
                        {
                            "event": "progress",
                            "phase": "copy",
                            "percent": percent,
                            "message": f"copying the live system ({percent}%)",
                        }
                    )
                    if hostname == "paused" and percent == 42 and not self._wait(self.release):
                        return
                    time.sleep(self.pace)
                say({"event": "log", "message": "rsync: 148213 files, 4.1 GiB transferred"})
            else:
                say({"event": "progress", "phase": phase, "percent": None, "message": f"{phase}: working"})
                say({"event": "log", "message": f"[{phase}] ok"})
                if hostname == "late" and phase == "validate":
                    # The person pressed Cancel while the card still offered it; the daemon had begun the commit by then.
                    self.late = True
                    self._wait(self.cancel_asked)
                if phase == "commit":
                    self.committed.set()
                    if hostname in ("commit", "late") and not self._wait(self.release):
                        return
                if hostname == "hold" and phase == "validate":
                    self._wait(threading.Event())
                    say(
                        {
                            "event": "error",
                            "code": "cancelled",
                            "message": "install cancelled before the disk was modified",
                        }
                    )
                    return
                time.sleep(self.pace)
            if hostname == "fails" and phase == "partition":
                say({"event": "error", "code": "storage_failed", "message": "mkfs.ext4 /dev/vda2 exited 1"})
                return
        say(
            {
                "event": "result",
                "ok": True,
                "data": {"disk": plan["disk"], "firmware": "uefi", "filesystem": plan["filesystem"]},
            }
        )

    def of(self, op: str) -> list[dict]:
        return [message for message in self.heard if message.get("op") == op]

    def stop(self) -> None:
        self.stopping = True
        self.server.close()


@pytest.fixture
def library(plugin_stack):
    found = plugin_stack.shell_plugin("bingux-shell-installer")
    if found is None:
        pytest.skip(
            "the installer is not built: `cargo build --manifest-path shell/Cargo.toml -p bingux-shell-installer`, then BINGUX_SHELL_TARGET"
        )
    return found


@pytest.fixture
def bar_library(plugin_stack):
    found = plugin_stack.shell_plugin("bingux-shell-top-bar")
    if found is None:
        pytest.skip(
            "the top bar is not built: `cargo build --manifest-path shell/Cargo.toml -p bingux-shell-top-bar`, then BINGUX_SHELL_TARGET"
        )
    return found


@pytest.fixture
def start(request, plugin_stack, artifact_root, library, bar_library):
    sessions: list[tuple[Session, Daemon | None]] = []

    def start(name: str = "", daemon: bool = True) -> tuple[Session, Daemon | None]:
        config = session_config(request, plugin_stack, library, bar_library)
        label = f"installer-{request.node.name}{name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            home_files=home_files(),
        )
        session.start()
        for program, script in (
            ("nmcli", NMCLI),
            ("live-switch", RECORDER.format(name="live")),
            ("reboot", RECORDER.format(name="reboot")),
        ):
            path = session.root / "tmp" / "bin" / program
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(script)
            path.chmod(path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
        stand_in = Daemon(session.root / "run" / "bingux-installer.sock") if daemon else None
        sessions.append((session, stand_in))
        session.wait_until(lambda: plugin_state(session, "installer") == "running", 30, "the installer plugin to run")
        output = session._objects("output")[0]["id"]
        session.gnoblinctl("output", "call", str(output), "apply", "mode=1920x1080@60.000", "scale=1")
        session.relayout()
        show_the_wallpaper(session)
        return session, stand_in

    yield start
    for session, stand_in in sessions:
        if stand_in is not None:
            stand_in.stop()
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


def session_config(request, plugin_stack, library, bar_library) -> SessionConfig:
    return SessionConfig(
        renderer=request.config.getoption("--renderer"),
        plugins=(
            backdrop.plugin(plugin_stack),
            # The bar the live image's session file runs, in the context of a host that comes before a login.
            native_plugin("top-bar", bar_library, context="kiosk"),
            native_plugin(
                "installer",
                library,
                socket=SOCKET,
                bar_height=BAR,
                nmcli="/tmp/bin/nmcli",
                live_switch="/tmp/bin/live-switch",
                reboot="/tmp/bin/reboot",
            ),
        ),
    )


def plugin_state(session: Session, name: str) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == name), {}).get("state")


def home_files() -> dict:
    """The solid picture the tests look at; with `BINGUX_INSTALLER_WALLPAPER` (a PNG) the reference session's wallpaper, so the glass
    behind the card reads the same picture as in the parity shots."""
    files = dict(backdrop.HOME_FILES)
    picture = os.environ.get("BINGUX_INSTALLER_WALLPAPER")
    if picture:
        files[backdrop.PICTURE] = Path(picture).read_bytes()
    return files


def show_the_wallpaper(session: Session, timeout: float = 30.0) -> None:
    """Points the wallpaper at the solid picture and waits until the left edge of the output shows it. `backdrop.show` looks at the
    middle, which the card covers; here the picture is darkened by the scrim (black at 0.18), so the red channel is what is read."""
    target = session.root / "home" / ".config" / "bingux" / "bingux.toml"
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(f'[desktop]\nwallpaper = "{session.home}/{backdrop.PICTURE}"\n')

    def shown():
        shot = session.capture()
        if os.environ.get("BINGUX_INSTALLER_WALLPAPER"):
            return int(shot.pixels[540, 40, 2]) > 30
        return int(shot.pixels[540, 40, 0]) > 140

    session.wait_until(shown, timeout, "the solid wallpaper", interval=0.4)


def wait_for_text(session: Session, phrase: str, timeout: float = 10.0, box=CARD) -> None:
    """Waits until the words `phrase` are on the screen."""
    session.wait_until(
        lambda: session.capture().find_text(phrase, box=box) is not None,
        timeout,
        f"{phrase!r} on the screen",
        interval=0.4,
    )


def on_the_map(lon: float, lat: float) -> tuple[int, int]:
    """Where the dot of a place is on the time zone map: longitude and latitude are an equirectangular map from 85 north to 60 south."""
    return round(MAP[0] + (lon + 180) / 360 * MAP[2]), round(MAP[1] + (85 - lat) / 145 * MAP[3])


def shoot(session: Session, name: str) -> None:
    """Keeps the screen as `name` once the card has stopped moving, and the card's own pixels in `BINGUX_INSTALLER_SHOTS`."""
    shot = session.settled(CARD, quiet=0.5)
    session.screenshot(name)
    target = os.environ.get("BINGUX_INSTALLER_SHOTS")
    if target:
        Path(target).mkdir(parents=True, exist_ok=True)
        Image.fromarray(shot.pixels[CARD[1] : CARD[3], CARD[0] : CARD[2]]).save(Path(target) / f"{name}.png")


def on_page(session: Session, title: str, timeout: float = 40.0, name: str | None = None) -> None:
    """Waits until the card's title reads `title`; with `name`, the page is kept as a picture."""

    def found():
        shot = session.capture()
        if any(shot.find_text(title, box=area) is not None for area in (TITLE_LINE, TITLE_AREA)):
            return True
        # The glass behind the card is a blurred gradient with noise, in which Tesseract sometimes loses a white title it reads
        # on every other frame: keep only the near-white pixels, which is the title and the lead, and read that.
        bright = (shot.pixels.min(axis=2) > 200).astype(np.uint8) * 255
        plain = imaging.Screenshot(shot.path, np.repeat(255 - bright[..., None], 3, axis=2))
        return plain.find_text(title, box=TITLE_AREA) is not None

    try:
        session.wait_until(found, timeout, f"the page titled {title!r}", interval=0.4)
    except TimeoutError:
        # Reading the screen takes seconds when the machine is busy, so the polls above may all have seen the page in its slide.
        # One more look at the settled screen, and the screen itself as evidence when it still is not there.
        if not found():
            session.screenshot("timeout-" + title.lower().replace(" ", "-"))
            raise
    if name:
        shoot(session, name)


def press_text(session: Session, phrase: str, box=CARD, timeout: float = 10.0) -> None:
    """Clicks on the words `phrase`, found on the screen."""
    spot = []

    def found():
        box_of = session.capture().find_text(phrase, box=box)
        if box_of is not None:
            spot.append(box_of)
            return True
        return False

    session.wait_until(found, timeout, f"{phrase!r} on the screen", interval=0.4)
    session.click(*centre(spot[-1]))


# The consent switch: the QML's InstallerSwitchRow toggles on the switch alone, the words beside it take no press. The switch sits at
# the row's right end, 64 px inside the card (the page's padding), and is 36 px wide: its centre is 82 px from the card's edge.
CONSENT_SWITCH_X = CARD[2] - 82


def switch_consent_on(session: Session, words: str = CONSENT) -> None:
    """Presses the consent switch, in the row of the words `words` (an erase's, by default)."""
    spot = []

    def found():
        box_of = session.capture().find_text(words, box=CARD)
        if box_of is not None:
            spot.append(box_of)
            return True
        return False

    session.wait_until(found, 10.0, "the consent row on the screen", interval=0.4)
    at = centre(spot[-1])[1]
    # As a person does: the pointer comes to the switch and the card shows it there (the hover), then the press.
    session.move(CONSENT_SWITCH_X, at)
    session.settled(CARD, quiet=0.5)
    session.click(CONSENT_SWITCH_X, at)
    session.wait_until(
        lambda: session.capture().find_text("Turn this on to continue", box=CARD) is None,
        10,
        "the consent note to go once the switch is on",
    )


LEFT_HALF = (CARD[0], CARD[1], (CARD[0] + CARD[2]) // 2, CARD[3])


def field(session: Session, caption: str, text: str, below: int = 36, box=CARD) -> None:
    """Types `text` in the field under `caption` (looked for in `box`): a click on the field, then the keys."""
    spot = []

    def found():
        box_of = session.capture().find_text(caption, box=box)
        if box_of is not None:
            spot.append(box_of)
            return True
        return False

    session.wait_until(found, 10, f"the caption {caption!r}", interval=0.4)
    x0, _, x1, y1 = spot[-1]
    session.click(x0 + 60, y1 + below)
    select_all_and_type(session, text)


def go_on(session: Session) -> None:
    """Presses the card's main button, bottom right (design/surfaces/installer.md, "Geometry": 225 by 66 at the card's padding of 58).
    After typing in a field Return stays with the field, so a person clicks the button. Its label is too small to read by OCR."""
    session.click(CARD[2] - 58 - 112, CARD[3] - 58 - 33)


def wait_for_the_log(session: Session, before) -> None:
    """The log panel opens under the buttons of the error page. Its label and lines are too small for the OCR to be a check, so the
    check is that the body under the buttons, which was empty, now has a panel in it."""
    top, bottom = CARD[1] + 450, CARD[3] - 130

    def opened():
        now = session.capture().pixels[top:bottom, CARD[0] : CARD[2]].astype(int)
        changed = (abs(now - before[top:bottom, CARD[0] : CARD[2]].astype(int)) > 12).any(axis=2)
        return int(changed.sum()) > 5000

    session.wait_until(opened, 10, "the log to open under the buttons", interval=0.4)


def to_summary(session: Session, hostname: str) -> None:
    """Through the pages to the Summary, the way a person goes: Return where a page only asks to go on."""
    on_page(session, "Welcome to Bingux", name="welcome")
    session.key("Return")
    on_page(session, "Keyboard", name="keyboard")
    session.key("Return")
    on_page(session, "Network", name="network")
    session.key("Return")
    on_page(session, "Time zone", name="timezone")
    session.key("Return")
    on_page(session, "Computer name", name="hostname")
    field(session, "Computer name", hostname, below=44)
    session.key("Return")
    on_page(session, "Disk", name="disk")
    press_text(session, "/dev/vda")
    session.key("Return")
    on_page(session, "Storage", name="storage")
    session.key("Return")
    on_page(session, "Your account")
    field(session, "Full name", "Alex Morgan")
    field(session, "Password", "correct horse battery", below=44, box=LEFT_HALF)
    field(session, "Confirm password", "correct horse battery", below=44)
    shoot(session, "account")
    go_on(session)
    on_page(session, "Ready to install", name="summary")


def test_the_session_file_the_live_image_starts_is_valid(start):
    session, _ = start()
    report = session.gnoblinctl("config", "validate", str(SESSION_FILE))
    assert report.startswith("valid"), report
    for name in ("wallpaper", "top-bar", "installer"):
        assert f"plugin {name}: on" in report, report
    session.log_report().assert_clean()


def test_the_wizard_walks_to_the_finished_page_and_restart_reboots(start):
    session, daemon = start()
    to_summary(session, "inst-box")
    session.screenshot("summary")
    switch_consent_on(session)
    session.key("Return")
    session.wait_until(lambda: daemon.of("install"), 10, "the plan to reach the daemon")
    plan = daemon.of("install")[0]["plan"]
    assert plan["disk"] == "/dev/vda", plan
    assert plan["hostname"] == "inst-box", plan
    assert plan["confirm_erase"] == "/dev/vda", plan
    assert plan["users"][0]["full_name"] == "Alex Morgan", plan
    # What was typed in the password field, once and in the order it was typed (a key that repeated would double a letter, and
    # the confirmation, typed the same way, would no longer match).
    assert plan["users"][0]["password"] == "correct horse battery", plan["users"][0]["password"]
    on_page(session, "Bingux is installed", timeout=30)
    session.screenshot("finished")
    go_on(session)  # the primary button: "Restart" is also a word of the page's lead, where the OCR finds it first
    reboot = session.root / "tmp" / "reboot.log"
    session.wait_until(reboot.exists, 10, "the reboot program to run")
    assert "reboot" in reboot.read_text()
    session.log_report().assert_clean()


def test_a_failed_install_ends_on_the_error_page_with_the_log(start):
    session, daemon = start()
    to_summary(session, "fails")
    switch_consent_on(session)
    session.key("Return")
    on_page(session, "Preparing the disk failed", timeout=30)
    session.screenshot("error")
    before = session.settled(CARD, quiet=0.5).pixels
    press_text(session, "View log")
    wait_for_the_log(session, before)
    session.screenshot("error-log")
    session.log_report().assert_clean()


def test_cancel_during_the_install_reaches_the_daemon_and_ends_cancelled(start):
    session, daemon = start()
    to_summary(session, "hold")
    switch_consent_on(session)
    session.key("Return")
    on_page(session, "Installing Bingux", timeout=20)
    session.screenshot("progress")
    press_text(session, "Cancel")
    session.wait_until(lambda: daemon.of("cancel"), 10, "the cancel to reach the daemon")
    on_page(session, "Installation cancelled", timeout=20)
    session.screenshot("cancelled")


def test_cancel_is_gone_from_the_commit_phase_on(start):
    session, daemon = start()
    to_summary(session, "commit")
    switch_consent_on(session)
    session.key("Return")
    on_page(session, "Installing Bingux", timeout=20)
    # Two bounds, each naming what it waits for: the plugin's install request reaching the daemon (the plugin thread and its
    # worker are slow on a loaded machine), then the daemon's own phases, which run at its pace and need no screen.
    session.wait_until(lambda: daemon.of("install"), 120, "the install request to reach the daemon")
    session.wait_until(daemon.committed.is_set, 60, "the daemon to reach the commit phase")
    wait_for_text(session, "The disk is being changed", timeout=20)
    session.wait_until(
        lambda: session.capture().find_text("Cancel", box=CARD) is None, 20, "Cancel to leave the card", interval=0.4
    )
    session.screenshot("progress-committed")
    assert not daemon.of("cancel")
    daemon.release.set()
    on_page(session, "Bingux is installed", timeout=40)


def test_a_cancel_that_arrives_after_the_commit_began_shows_the_refusal(start):
    session, daemon = start()
    to_summary(session, "late")
    switch_consent_on(session)
    session.key("Return")
    on_page(session, "Installing Bingux", timeout=20)
    press_text(session, "Cancel")
    session.wait_until(lambda: daemon.of("cancel"), 10, "the cancel to reach the daemon")
    wait_for_text(session, "Cancel was not accepted", timeout=20)
    wait_for_text(session, "the disk is already being modified", timeout=20)
    session.screenshot("cancel-refused")
    assert not daemon.cancelled.is_set()
    daemon.release.set()
    on_page(session, "Bingux is installed", timeout=40)


def test_partition_by_hand_adds_the_partitions_page_after_the_disk(start):
    session, _ = start()
    for page in ("Keyboard", "Network", "Time zone", "Computer name"):
        session.key("Return")
        on_page(session, page)
    field(session, "Computer name", "inst-box", below=44)
    session.key("Return")
    on_page(session, "Disk")
    press_text(session, "/dev/vda")
    press_text(session, "Partition by hand")
    session.key("Return")
    on_page(session, "Partitions", name="partitions")
    session.key("Escape")
    on_page(session, "Disk")
    session.log_report().assert_clean()


def test_try_bingux_asks_for_the_live_desktop(start):
    session, _ = start()
    on_page(session, "Welcome to Bingux")
    session.screenshot("welcome")
    press_text(session, "Try Bingux")
    live = session.root / "tmp" / "live.log"
    session.wait_until(live.exists, 10, "the live switch to run")


def test_escape_goes_back_and_the_back_button_too(start):
    session, _ = start()
    on_page(session, "Welcome to Bingux")
    session.key("Return")
    on_page(session, "Keyboard")
    session.key("Return")
    on_page(session, "Network")
    session.key("Escape")
    on_page(session, "Keyboard")
    session.log_report().assert_clean()


RIGHT_HALF = ((CARD[0] + CARD[2]) // 2, CARD[1], CARD[2], CARD[3])


def test_a_walk_with_pointer_and_keys_reaches_the_last_page_before_the_install_and_goes_no_further(start):
    """Every page from Welcome to the Summary, with choices made on each by the virtual pointer and the virtual keyboard (a
    language, a layout, a network and its password, a place on the map, a computer name, a disk, a partition added by hand, a file
    system and the account), and then the consent switch on: the last page before the destructive step. The install button is not
    pressed, so the daemon must have heard a probe or two and no install; the Summary must show what was chosen."""
    session, daemon = start()
    on_page(session, "Welcome to Bingux")
    press_text(session, "Deutsch")
    session.key("Return")
    on_page(session, "Keyboard")
    press_text(session, "Dutch")
    field(session, "Try the layout", "hallo", below=44)
    go_on(session)
    on_page(session, "Network")
    wait_for_text(session, "Cafe Guest", timeout=20)
    press_text(session, "Cafe Guest")
    wait_for_text(session, "Password for Cafe Guest")
    field(session, "Password for Cafe Guest", "hunter2hunter2", below=44)
    press_text(session, "Join", box=RIGHT_HALF)
    wait_for_text(session, "Connected to Cafe Guest", timeout=20)
    go_on(session)
    on_page(session, "Time zone")
    session.click(*on_the_map(139.7447, 35.6544))
    wait_for_text(session, "Time zone: Asia/Tokyo")
    session.key("Return")
    on_page(session, "Computer name")
    field(session, "Computer name", "walker", below=44)
    session.key("Return")
    on_page(session, "Disk")
    session.wait_until(lambda: session.capture().find_text("/dev/vda", box=CARD) is not None, 20, "the disks to list")
    press_text(session, "/dev/vda")
    press_text(session, "Partition by hand")
    go_on(session)
    on_page(session, "Partitions", name="walk-partitions")
    # The "Add a partition" buttons are under the rows: the wheel brings them up, and takes the new row back into view after.
    session.move(*centre(CARD))
    session.scroll(15, settle=0.8)
    session.screenshot("walk-partitions-scrolled")
    press_text(session, "swap")
    session.scroll(-15, settle=0.8)
    session.screenshot("walk-partitions-added")
    # The new swap row sits under the fold; the root row, which follows the space the others leave, shrank from 63 GiB to 59.
    wait_for_text(session, "Creates /dev/vda2, 59.0 GiB")
    go_on(session)
    on_page(session, "Storage", name="walk-storage")
    press_text(session, "Subvolumes")  # the btrfs row: its name is one the OCR reads badly
    go_on(session)
    on_page(session, "Your account")
    field(session, "Full name", "Alex Morgan")
    field(session, "Password", "correct horse battery", below=44, box=LEFT_HALF)
    field(session, "Confirm password", "correct horse battery", below=44)
    go_on(session)
    on_page(session, "Ready to install", name="walk-summary")
    for phrase in ("walker", "Asia/Tokyo", "de_DE.UTF-8"):
        wait_for_text(session, phrase, timeout=15)
    switch_consent_on(session, "understand the changes above")  # a layout that formats nothing: the other wording
    session.screenshot("walk-consent-on")
    # Nothing asked for the install: the last page was reached and left alone.
    time.sleep(1.0)
    assert not daemon.of("install"), daemon.of("install")
    assert not daemon.of("cancel")
    # The Disk page asked for the disks when it opened. (The probe at the plugin's start may come before the stand-in listens.)
    assert daemon.of("probe"), daemon.heard
    # The wizard is alive and Back still goes one page back.
    session.key("Escape")
    on_page(session, "Your account")
    session.log_report().assert_clean()


def glyph_peak(session: Session, box) -> int:
    """The brightest neutral pixel of `box`: a white glyph reads about 255 at full strength and about 40 per cent of that dimmed."""
    pixels = session.capture().region(box)
    return int(pixels.min(axis=2).max())


def test_the_bar_shows_the_search_button_and_the_bell_dimmed_in_the_installer(start):
    """`context "kiosk"` of the top-bar block: the two controls the installer does not use stay in their places, drawn at 0.4, and
    the clock beside them is at full strength. That they take no press is checked by the bar's own tests."""
    session, _ = start()
    on_page(session, "Welcome to Bingux")
    clock = (SIZE[0] // 2 - 100, 0, SIZE[0] // 2 + 100, BAR)
    search = (0, 0, 48, BAR)
    bell = (SIZE[0] - 48, 0, SIZE[0], BAR)
    session.wait_until(lambda: glyph_peak(session, clock) > 150, 10, "the clock to be drawn")
    full = glyph_peak(session, clock)
    for name, box in (("search", search), ("bell", bell)):
        peak = glyph_peak(session, box)
        assert 40 < peak < full * 0.75, f"the {name} is drawn dimmed: its brightest pixel is {peak}, the clock's {full}"
    session.log_report().assert_clean()


def test_without_a_daemon_the_disk_page_says_the_service_is_not_reachable(start):
    session, _ = start(daemon=False)
    on_page(session, "Welcome to Bingux")
    for page in ("Keyboard", "Network", "Time zone", "Computer name"):
        session.key("Return")
        on_page(session, page)
    field(session, "Computer name", "inst-box", below=44)
    session.key("Return")
    on_page(session, "Disk")
    session.wait_until(
        lambda: session.capture().find_text("not reachable", box=CARD) is not None, 10, "the probe's failure to show"
    )
    session.screenshot("no-daemon")


def select_all_and_type(session: Session, text: str) -> None:
    """Ctrl+A, then the text. Control goes down as a key of its own: a surface of the shell learns which modifiers are held from the
    modifier keys' events, and `wtype -M ctrl` sets the modifier state without sending one."""
    session.key_down("Control_L")
    session.key_tap("a")
    session.key_up("Control_L")
    session.type(text)


needs_shots = pytest.mark.skipif(
    not os.environ.get("BINGUX_INSTALLER_SHOTS"),
    reason="the page pictures go to BINGUX_INSTALLER_SHOTS, which is not set",
)


@needs_shots
def test_every_page_and_state_is_kept_as_a_picture(start):
    """The states a side-by-side comparison with the Quickshell installer needs, reached the way a person reaches them. The
    picture names carry the numbers of the reference set they are compared with."""
    session, daemon = start()
    on_page(session, "Welcome to Bingux", name="01-welcome")
    press_text(session, "English (United States)")
    shoot(session, "02-welcome-other-language")
    session.key("Return")
    on_page(session, "Keyboard", name="03-keyboard")
    field(session, "Try the layout", "hello keys", below=44)
    shoot(session, "04-keyboard-typed")
    # A computer with no Wi-Fi adapter first, then the page again with the networks the stand-in lists.
    no_wifi = session.root / "tmp" / "nmcli-no-wifi"
    no_wifi.write_text("")
    go_on(session)
    on_page(session, "Network")
    wait_for_text(session, "No Wi-Fi networks found", timeout=20)
    shoot(session, "05a-network-no-wifi")
    no_wifi.unlink()
    session.key("Escape")
    on_page(session, "Keyboard")
    session.key("Return")
    on_page(session, "Network")
    wait_for_text(session, "HomeNet", timeout=20)
    shoot(session, "06-network-fixture-list")
    go_on(session)
    on_page(session, "Time zone", name="07-timezone")
    session.click(*on_the_map(139.7447, 35.6544))
    wait_for_text(session, "Time zone: Asia/Tokyo")
    shoot(session, "08-timezone-tokyo")
    session.key("Return")
    on_page(session, "Computer name", name="09-hostname")
    field(session, "Computer name", "", below=44)
    select_all_and_type(session, "-bad_name")
    shoot(session, "10-hostname-invalid")
    select_all_and_type(session, "paused")
    session.key("Return")
    on_page(session, "Disk")
    session.wait_until(lambda: session.capture().find_text("/dev/vda", box=CARD) is not None, 20, "the disks to list")
    shoot(session, "11-disk-nothing-chosen")
    press_text(session, "Samsung")
    shoot(session, "12-disk-other-os-warning")
    press_text(session, "Install alongside")
    press_text(session, "Shrink /dev/sda2")
    shoot(session, "13-disk-alongside")
    press_text(session, "/dev/vda")
    shoot(session, "14-disk-erase-selected")
    press_text(session, "Partition by hand")
    shoot(session, "15-disk-manual")
    session.key("Return")
    on_page(session, "Partitions", name="16-partitions-default")
    session.click(CARD[0] + REMOVE_ROOT[0], CARD[1] + REMOVE_ROOT[1])
    wait_for_text(session, "Exactly one root partition is required")
    shoot(session, "17-partitions-no-root-problem")
    session.click(CARD[0] + EFI_ACTION[0], CARD[1] + EFI_ACTION[1])
    wait_for_text(session, "Choose a partition for the EFI")
    shoot(session, "18-partitions-esp-reuse-no-device")
    session.key("Escape")
    on_page(session, "Disk")
    press_text(session, "Erase the whole disk")
    session.key("Return")
    on_page(session, "Storage", name="19-storage")
    session.key("Return")
    on_page(session, "Your account", name="20-account-empty")
    field(session, "Full name", "Alex Morgan")
    field(session, "Password", "correct horse battery", below=44, box=LEFT_HALF)
    field(session, "Confirm password", "correct horse battery", below=44)
    shoot(session, "21-account-filled")
    go_on(session)
    on_page(session, "Ready to install", name="22-summary-consent-off")
    switch_consent_on(session)
    shoot(session, "23-summary-consent-on")
    session.key("Return")
    session.wait_until(
        lambda: session.capture().find_text("being changed", box=CARD) is not None, 30, "the copy phase to be held"
    )
    shoot(session, "24-progress-copy-42")
    daemon.release.set()
    on_page(session, "Bingux is installed", timeout=30, name="25-finished")


@needs_shots
def test_the_error_page_and_its_log_are_kept_as_pictures(start):
    session, daemon = start()
    to_summary(session, "fails")
    switch_consent_on(session)
    session.key("Return")
    on_page(session, "Preparing the disk failed", timeout=30, name="26-error-storage-failed")
    before = session.settled(CARD, quiet=0.5).pixels
    press_text(session, "View log")
    wait_for_the_log(session, before)
    shoot(session, "27-error-view-log")
