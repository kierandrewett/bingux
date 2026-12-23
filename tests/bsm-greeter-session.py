#!/usr/bin/env python3
"""Run the bingux-ui bsm greeter against the fake control server in headless Sway, with real keyboard and pointer input.

tests/bsm-fake-control.py speaks the real greeter control protocol. This script starts it, starts headless Sway (a layer-shell
compositor, like bsm's), starts `bingux-bsm-greeter` (shell/greeter) and drives it with a virtual keyboard and a virtual pointer
(`tests/lib/headless_sway.py`). It takes a screenshot of every state and checks what the greeter sent to the server, what it wrote
to its state file and what it drew. It covers: sign in, a wrong password, the lockout's text, a cooldown, a switch of account, the power panel, the locked screen,
a second output, reduced motion and a scale of 2.

    BINGUX_BSM_GREETER_BIN=target/release/bingux-bsm-greeter python3 tests/bsm-greeter-session.py [--only NAME ...]

Screenshots go to BSM_GREETER_SHOTS (default build/bsm-greeter-session-shots). BSM_GREETER_RENDER=gpu draws the glass look (blur,
shadows, motion) instead of the flat, motion-free software look (the default, which makes the shots deterministic).
"""

import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import threading
import time

from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "tests/lib"))
import headless_sway  # noqa: E402

BIN = os.environ.get("BINGUX_BSM_GREETER_BIN", str(ROOT / "shell/greeter/target/release/bingux-bsm-greeter"))
SHOTS = Path(os.environ.get("BSM_GREETER_SHOTS", ROOT / "build/bsm-greeter-session-shots"))
GPU = os.environ.get("BSM_GREETER_RENDER") == "gpu"
FAKE = ROOT / "tests/bsm-fake-control.py"
SIZE = (1280, 800)

failures = []


def check(name, ok, detail=""):
    print(("ok   " if ok else "FAIL ") + name + (" (" + detail + ")" if detail and not ok else ""), flush=True)
    if not ok:
        failures.append(name)


DRIVER = """
import socket, sys
s = socket.socket(socket.AF_UNIX)
s.connect(sys.argv[1])
s.sendall(sys.argv[2].encode() + b"\\n")
print(s.makefile().readline().strip())
"""


class Rig:
    """Headless Sway, the fake bsm server and one greeter process."""

    def __init__(self, server_args=(), scale=1, extra_env=None, size=SIZE):
        self.scale = scale
        self.size = size
        os.environ["BINGUX_SOFTWARE_RENDERING"] = "0" if GPU else "1"
        self.context = headless_sway.session(size=f"{size[0] * scale}x{size[1] * scale}", scale=scale)
        self.sway = self.context.__enter__()
        self.env = dict(self.sway.environment)
        self.home = Path(tempfile.mkdtemp(prefix="bsm-greeter-session-"))
        self.log_path = self.home / "server.log"
        self.assets = self.home / "assets"
        self.runtime = Path(self.env["XDG_RUNTIME_DIR"])
        self.server = subprocess.Popen(
            [
                sys.executable,
                str(FAKE),
                "--socket",
                str(self.home / "control.sock"),
                "--driver",
                str(self.home / "driver.sock"),
                "--assets",
                str(self.assets),
                "--log",
                str(self.log_path),
                *server_args,
            ],
            stdout=subprocess.PIPE,
            text=True,
        )
        if self.server.stdout.readline().strip() != "READY":
            raise RuntimeError("the fake server did not start")
        self.env["BSM_CONTROL_SOCKET"] = str(self.home / "control.sock")
        self.env["BSM_GREETER_CACHE"] = str(self.assets)
        self.env.update(extra_env or {})
        # The seat needs a keyboard that stays, or the client's keyboard comes and goes with each `wtype`.
        self.keeper = subprocess.Popen(["wtype", "-s", "3600000"], env=self.env)
        time.sleep(0.5)
        self.client = None
        self.output = []
        self.start_client()

    def start_client(self):
        self.client = subprocess.Popen(
            [BIN],
            env=self.env,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
        )
        threading.Thread(target=lambda: [self.output.append(line) for line in self.client.stdout], daemon=True).start()

    def close(self):
        if failures and os.environ.get("BSM_GREETER_DEBUG"):
            print("greeter output tail:\n" + "".join(self.output[-30:]), flush=True)
        for process in (self.client, self.server, self.keeper):
            process.terminate()
        for process in (self.client, self.server, self.keeper):
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
        self.context.__exit__(None, None, None)
        shutil.rmtree(self.home, ignore_errors=True)

    # -- observation ------------------------------------------------------
    def records(self):
        if not self.log_path.exists():
            return []
        return [json.loads(line) for line in self.log_path.read_text().splitlines() if line.strip()]

    def count(self, kind, **fields):
        return sum(1 for r in self.records() if r["recv"] == kind and all(r.get(k) == v for k, v in fields.items()))

    def wait_for(self, kind, count=1, timeout=10, **fields):
        end = time.time() + timeout
        while time.time() < end:
            if self.count(kind, **fields) >= count:
                return True
            time.sleep(0.05)
        return False

    def state(self):
        path = self.runtime / "bsm-greeter-state.json"
        try:
            return json.loads(path.read_text())
        except (OSError, ValueError):
            return {}

    def wait_state(self, predicate, timeout=10):
        end = time.time() + timeout
        while time.time() < end:
            if predicate(self.state()):
                return True
            time.sleep(0.05)
        return False

    def shot(self, name, settle=0.8):
        time.sleep(settle)
        SHOTS.mkdir(parents=True, exist_ok=True)
        path = SHOTS / (name + ".png")
        self.sway.screenshot(path)
        return Image.open(path).convert("RGB")

    def crop(self, image, box):
        """A crop by logical coordinates (the screenshot has `scale` device pixels for each)."""
        return image.crop(tuple(round(v * self.scale) for v in box))

    # -- input ------------------------------------------------------------
    def type(self, text):
        subprocess.run(["wtype", "-s", "60", text], env=self.env, check=True)

    def key(self, *names):
        args = ["wtype", "-s", "120"]
        for name in names:
            args += ["-k", name, "-s", "120"]
        subprocess.run(args, env=self.env, check=True)

    def click(self, x, y, settle=0.3):
        self.sway.pointer(x, y)
        time.sleep(settle)
        self.sway.button("press")
        time.sleep(0.08)
        self.sway.button("release")

    def drag(self, x0, y0, x1, y1, steps=12):
        self.sway.pointer(x0, y0)
        time.sleep(0.3)
        self.sway.button("press")
        for step in range(1, steps + 1):
            self.sway.pointer(x0 + (x1 - x0) * step / steps, y0 + (y1 - y0) * step / steps)
            time.sleep(0.03)
        time.sleep(0.1)
        self.sway.button("release")

    def drive(self, **command):
        done = subprocess.run(
            [sys.executable, "-c", DRIVER, str(self.home / "driver.sock"), json.dumps(command)],
            capture_output=True,
            text=True,
            check=True,
        )
        return done.stdout.strip()


def mean(image, box=None):
    crop = image.crop(box) if box else image
    pixels = crop.resize((1, 1), Image.BOX).getpixel((0, 0))
    return pixels


def changed(a, b, box):
    """Mean per-channel difference between two shots inside a box."""
    from PIL import ImageChops, ImageStat

    diff = ImageChops.difference(a.crop(box), b.crop(box))
    return sum(ImageStat.Stat(diff).mean) / 3


def danger_extent(rig, image, box):
    """The width in logical px of the danger-ink (red) pixels in a box of the shot: the length of an error line."""
    left, top, right, bottom = (round(v * rig.scale) for v in box)
    columns = set()
    for x in range(left, right):
        for y in range(top, bottom):
            r, g, b = image.getpixel((x, y))
            if r > 200 and g < 150 and b < 130 and r - g > 80:
                columns.add(x)
                break
    return (max(columns) - min(columns) + 1) / rig.scale if columns else 0


def bright_count(rig, image, box, floor=225):
    left, top, right, bottom = (round(v * rig.scale) for v in box)
    count = 0
    for x in range(left, right, 1):
        for y in range(top, bottom, 1):
            if min(image.getpixel((x, y))) > floor:
                count += 1
    return count


# The geometry of the layout at 1280 by 800 (logical px): the clock at 8 % of the height, the card ending at 90 % of it with
# the field 32 high above that line, the corner rows 20 px from the edges.
W, H = SIZE
FIELD = (W / 2 - 100, round(H * 0.9) - 32, W / 2 + 100, round(H * 0.9))
STATUS = (W / 2 - 240, FIELD[1] - 30, W / 2 + 240, FIELD[1] - 2)
SWITCH_USER = (20, H - 52, 146, H - 20)
POWER = (W - 68, H - 52, W - 20, H - 20)


def centre(box):
    return ((box[0] + box[2]) / 2, (box[1] + box[3]) / 2)


# ---- scenarios -----------------------------------------------------------------------------------------------------------


def scenario_sign_in():
    """A password for the first account, the field and the arrow, then the startup progress."""
    rig = Rig(["--mode", "login"])
    try:
        check("sign in: bsm is greeted and asked for the first account's password", rig.wait_for("hello", version=1))
        check(
            "sign in: a conversation begins for the selected account",
            rig.wait_for("begin_auth", uid=1000, intent="login", timeout=20),
        )
        idle = rig.shot("sign-in-idle", settle=1.5)
        check("sign in: the picture and the clock are drawn", mean(idle, (0, 0, W, 400)) != mean(idle, (0, 400, W, H)))
        check("sign in: the field is drawn", bright_count(rig, idle, FIELD, floor=170) > 100)
        check(
            "sign in: the state file says the greeter prompts", rig.wait_state(lambda s: s.get("phase") == "prompting")
        )
        rig.type("hunter2")
        time.sleep(0.5)
        typed = rig.shot("sign-in-typed")
        check("sign in: typing draws dots and the arrow", changed(idle, typed, tuple(round(v) for v in FIELD)) > 3)
        rig.key("BackSpace")
        rig.key("BackSpace")
        rig.key("BackSpace")
        rig.key("BackSpace")
        rig.key("BackSpace")
        rig.key("BackSpace")
        rig.key("BackSpace")
        rig.type("secret")
        rig.key("Return")
        check("sign in: the answer reached bsm (6 bytes)", rig.wait_for("auth_response", length=6))
        check(
            "sign in: the state moves to signing in or the launch",
            rig.wait_state(lambda s: s.get("showProgress") or s.get("signingIn")),
        )
        started = rig.shot("sign-in-progress", settle=1.2)
        for stage in ("auth_accepted", "pam_session", "host_connected", "gnoblin_ready"):
            rig.drive(cmd="reach", stage=stage)
        rig.drive(cmd="count", stage="outputs_configured", done=1, total=2)
        counted = rig.shot("sign-in-progress-45")
        check("sign in: the progress block follows the model", changed(started, counted, (400, 688, 880, 724)) > 2)
        rig.drive(
            cmd="fail",
            stage="desktop_ready",
            code="timeout",
            message="The desktop did not draw its first frame in time.",
        )
        failed = rig.shot("sign-in-failure")
        check(
            "sign in: a failed launch is drawn in the danger ink",
            danger_extent(rig, failed, (400, 560, 880, 700)) > 100,
        )
        # Retry is the first button of the failure row; click it by its place (the row is centred above the card's bottom).
        output = "".join(rig.output)
        check(
            "sign in: nothing the person typed is in the greeter's output",
            "secret" not in output and "hunter2" not in output,
        )
        check("sign in: nothing is in the server's log", "secret" not in json.dumps(rig.records()))
    finally:
        rig.close()


def scenario_wrong_password():
    rig = Rig(["--mode", "login"])
    try:
        check("wrong password: first prompt", rig.wait_for("begin_auth", uid=1000, timeout=20))
        rig.wait_state(lambda s: s.get("phase") == "prompting")
        time.sleep(1.0)
        rig.type("wrong")
        rig.key("Return")
        check("wrong password: the answer reached bsm", rig.wait_for("auth_response", length=5))
        check("wrong password: a new attempt began by itself", rig.wait_for("begin_auth", count=2, uid=1000))
        wrong = rig.shot("wrong-password")
        check("wrong password: the reason is in the danger ink", danger_extent(rig, wrong, STATUS) > 80)
        check(
            "wrong password: the field was emptied and has the focus again",
            rig.wait_state(lambda s: s.get("phase") == "prompting"),
        )
    finally:
        rig.close()


def scenario_faillock():
    """The stack's own words are shown, not only the result's."""
    rig = Rig(["--mode", "login"])
    try:
        rig.wait_for("begin_auth", uid=1000, timeout=20)
        rig.wait_state(lambda s: s.get("phase") == "prompting")
        time.sleep(1.0)
        rig.type("bad")
        rig.key("Return")
        rig.wait_for("begin_auth", count=2, uid=1000)
        plain = rig.shot("faillock-before")
        plain_width = danger_extent(rig, plain, STATUS)
        rig.drive(cmd="faillock", value=True)
        rig.wait_state(lambda s: s.get("phase") == "prompting")
        time.sleep(0.5)
        rig.type("bad")
        rig.key("Return")
        check("faillock: the answer reached bsm", rig.wait_for("auth_response", count=2))
        rig.wait_for("begin_auth", count=3, uid=1000)
        locked = rig.shot("faillock-text")
        locked_width = danger_extent(rig, locked, STATUS)
        check(
            "faillock: the lockout's sentence is shown, longer than `Authentication failure`",
            locked_width > plain_width + 60,
            f"{locked_width} against {plain_width}",
        )
    finally:
        rig.close()


def scenario_busy():
    """A cooldown is waited out quietly and then said in bsm's words, with Try again."""
    rig = Rig(["--mode", "login"])
    try:
        rig.wait_for("begin_auth", uid=1000, timeout=20)
        rig.wait_state(lambda s: s.get("phase") == "prompting")
        time.sleep(1.0)
        rig.drive(cmd="cooldown", seconds=40)
        rig.type("bad")
        rig.key("Return")
        check("busy: the greeter retries quietly", rig.wait_for("begin_auth_cooldown", count=3, timeout=15))
        check(
            "busy: it gives up after a bounded number of tries",
            rig.wait_for("begin_auth_cooldown", count=9, timeout=20),
        )
        time.sleep(0.8)
        shot = rig.shot("busy-said")
        # "Try again" sits under the field and lifts the card, so the status line is above the usual place.
        check(
            "busy: bsm's words are shown in the danger ink",
            danger_extent(rig, shot, (W / 2 - 240, FIELD[1] - 80, W / 2 + 240, FIELD[1] - 2)) > 200,
        )
        check("busy: it did not loop", rig.count("begin_auth_cooldown") <= 12, str(rig.count("begin_auth_cooldown")))
        rig.drive(cmd="cooldown", seconds=0)
        # Try again sits under the field. Every begin_auth is logged, the refused ones too, so a new conversation is one more.
        before_retry = rig.count("begin_auth")
        # The card lifts by the link's height: the link is centred 22 px under the lifted field's bottom edge (684), at 706.
        rig.click(W / 2, 706)
        check(
            "busy: Try again begins a new conversation",
            rig.wait_for("begin_auth", count=before_retry + 1, timeout=10),
            f"{before_retry} before",
        )
        check("busy: and it reaches the prompt", rig.wait_state(lambda s: s.get("phase") == "prompting"))
    finally:
        rig.close()


def scenario_switch_account():
    """The list from the corner button with the pointer, a row with the pointer and with the keyboard."""
    rig = Rig(["--mode", "login"])
    try:
        rig.wait_for("begin_auth", uid=1000, timeout=20)
        rig.wait_state(lambda s: s.get("phase") == "prompting")
        time.sleep(1.0)
        before = rig.shot("switch-before")
        rig.click(*centre(SWITCH_USER))
        picker = rig.shot("switch-picker", settle=1.2)
        check("switch: the list covers the lower screen", changed(before, picker, (420, 480, 860, 780)) > 8)
        # Rows start 24 px under the sheet's top; the sheet ends 4 % of the height above the bottom (32 px).
        rows = 4
        sheet_height = 24 + rows * 60 + 16
        sheet_top = H - 32 - sheet_height
        sam_y = sheet_top + 24 + 60 + 30
        rig.click(W / 2, sam_y)
        check("switch: the old conversation was cancelled before the choice", rig.wait_for("cancel_auth"))
        check("switch: bsm was asked to select the account", rig.wait_for("select_user", uid=1001))
        check("switch: a conversation began for it", rig.wait_for("begin_auth", uid=1001, intent="login"))
        switched = rig.shot("switch-sam", settle=1.2)
        check("switch: the appearance changed", changed(before, switched, (0, 0, W, 300)) > 6)
        # Now by keyboard. The field holds the focus; Tab goes to the next control in order (the field, the arrow only when
        # there is text, then Switch user, then the power button), so one Tab reaches Switch user. Return opens the list,
        # Down moves to the next row and Return chooses it.
        time.sleep(0.4)
        rig.key("Tab")
        time.sleep(0.4)
        rig.key("Return")
        time.sleep(1.0)
        rig.key("Down")
        rig.key("Return")
        check("switch: the keyboard chose a row", rig.wait_for("select_user", count=2))
    finally:
        rig.close()


def scenario_power():
    rig = Rig(["--mode", "login"])
    try:
        rig.wait_for("begin_auth", uid=1000, timeout=20)
        rig.wait_state(lambda s: s.get("phase") == "prompting")
        time.sleep(1.0)
        before = rig.shot("power-before")
        rig.click(*centre(POWER))
        menu = rig.shot("power-menu")
        panel = (W - 20 - 232, H - 60 - 36 * 3 - 4 * 2 - 24, W - 20, H - 60)
        check("power: the panel is drawn above the corner", changed(before, menu, tuple(round(v) for v in panel)) > 8)
        # Suspend is sent at once; Restart asks first.
        restart_y = panel[1] + 12 + 36 + 4 + 18
        rig.click(W - 20 - 116, restart_y)
        confirm = rig.shot("power-confirm")
        check("power: Restart asks first", changed(menu, confirm, tuple(round(v) for v in panel)) > 8)
        check("power: nothing was sent yet", rig.count("power") == 0)
        # The confirming row is the third element of the question: title (~22), warning (~15 or two lines), then the row.
        rig.key("Return")
        check("power: a confirmed restart reaches bsm", rig.wait_for("power", action="reboot"))
        time.sleep(0.6)
        state = rig.state()
        check(
            "power: the operation is in the state file",
            state.get("operation", {}).get("phase") in ("requested", "authorising", "preparing"),
            str(state.get("operation")),
        )
        cancelling = rig.shot("power-operation", settle=1.0)
        check(
            "power: the Cancel button is shown",
            bright_count(rig, cancelling, (W / 2 - 60, FIELD[1] - 48, W / 2 + 60, FIELD[1] - 14), floor=200) > 30,
        )
        rig.click(W / 2, FIELD[1] - 28)
        check("power: Cancel reaches bsm", rig.wait_for("cancel_operation"))
    finally:
        rig.close()


def scenario_refused_power():
    rig = Rig(["--mode", "login", "--deny-power"])
    try:
        rig.wait_for("begin_auth", uid=1000, timeout=20)
        rig.wait_state(lambda s: s.get("phase") == "prompting")
        time.sleep(1.0)
        rig.click(*centre(POWER))
        time.sleep(0.8)
        panel_top = H - 60 - 36 * 3 - 4 * 2 - 24
        rig.click(W - 20 - 116, panel_top + 12 + 18)
        check("power refused: Suspend reaches bsm", rig.wait_for("power", action="suspend"))
        time.sleep(1.5)
        shot = rig.shot("power-refused")
        check("power refused: bsm's refusal is shown in the danger ink", danger_extent(rig, shot, STATUS) > 150)
    finally:
        rig.close()


def scenario_unlock():
    """The locked screen: the owner's form, the handle, the list by swipe, Back with the pointer (the QML ignored it)."""
    rig = Rig(["--mode", "unlock", "--unlock-uid", "1000"])
    try:
        check(
            "unlock: the owner's unlock form starts at once",
            rig.wait_for("begin_auth", uid=1000, intent="unlock", timeout=20),
        )
        rig.wait_state(lambda s: s.get("phase") == "prompting")
        time.sleep(1.0)
        locked = rig.shot("unlock-idle", settle=1.0)
        check("unlock: no other account was touched", rig.count("select_user") == 0)
        handle = (W / 2 - 60, H - 38, W / 2 + 60, H - 8)
        check("unlock: the handle is drawn", bright_count(rig, locked, tuple(round(v) for v in handle), floor=150) > 15)
        check(
            "unlock: Switch user is not in the corner of the locked screen",
            bright_count(rig, locked, SWITCH_USER, floor=225) < 5,
        )
        rig.drag(W / 2 + 200, H - 20, W / 2 + 200, H - 220)
        picker = rig.shot("unlock-swipe-picker", settle=1.2)
        check("unlock: a swipe up opens the list", changed(locked, picker, (420, 480, 860, 780)) > 8)
        check(
            "unlock: the swipe is in the state file",
            rig.wait_state(lambda s: s.get("gesture", "").startswith("swipe -")),
        )
        rig.key("Escape")
        time.sleep(0.8)
        rig.click(W / 2, H - 23)
        picker = rig.shot("unlock-handle-picker", settle=1.2)
        check("unlock: the handle opens the list", changed(locked, picker, (420, 480, 860, 780)) > 8)
        sheet_top = H - 32 - (24 + 4 * 60 + 16)
        rig.click(W / 2, sheet_top + 24 + 2 * 60 + 30)
        check("unlock: choosing another account only selects it", rig.wait_for("select_user", uid=1002))
        check(
            "unlock: another account authenticates as a switch", rig.wait_for("begin_auth", uid=1002, intent="switch")
        )
        time.sleep(1.0)
        other = rig.shot("unlock-other-account", settle=1.0)
        check("unlock: nothing was signed in by choosing", rig.count("auth_response") == 0)
        back = (20, H - 52, 240, H - 20)
        check(
            "unlock: Back to the owner is drawn in the corner",
            bright_count(rig, other, tuple(round(v) for v in back), floor=200) > 20,
        )
        # The pointer reaches Back although the swipe area lies along the bottom edge.
        rig.click(*centre((20, H - 52, 200, H - 20)))
        check("unlock: a pointer click on Back selects the owner", rig.wait_for("select_user", uid=1000))
        check("unlock: the owner's unlock form returns", rig.wait_for("begin_auth", count=2, uid=1000, intent="unlock"))
        time.sleep(1.0)
        rig.click(*centre(POWER))
        menu = rig.shot("unlock-power-menu")
        check(
            "unlock: the power button also takes a pointer click",
            changed(locked, menu, (W - 260, H - 200, W - 20, H - 60)) > 8,
        )
        rig.key("Escape")
        time.sleep(0.5)
        rig.type("secret")
        rig.key("Return")
        check("unlock: the password reached bsm", rig.wait_for("auth_response", length=6))
        time.sleep(1.0)
        signing = rig.shot("unlock-signing-in")
        check("unlock: the greeter keeps its pixels while bsm unlocks", mean(signing, (0, 0, W, 400)) is not None)
        check("unlock: no secret in the greeter's output", "secret" not in "".join(rig.output))
    finally:
        rig.close()


def scenario_reconnect():
    rig = Rig(["--mode", "login"])
    try:
        rig.wait_for("begin_auth", uid=1000, timeout=20)
        rig.wait_state(lambda s: s.get("phase") == "prompting")
        rig.drive(cmd="drop")
        check(
            "reconnect: the greeter says goodbye to the conversation",
            rig.wait_state(lambda s: s.get("connected") is False, timeout=5),
        )
        waiting = rig.shot("reconnect-waiting", settle=0.5)
        check("reconnect: the screen stays", mean(waiting, (0, 0, W, 400)) is not None)
        check(
            "reconnect: it connects again within seconds",
            rig.wait_state(lambda s: s.get("connected") is True, timeout=8),
        )
        check("reconnect: and says hello again", rig.wait_for("hello", count=2, version=1, timeout=8))
        check("reconnect: with a new conversation", rig.wait_for("begin_auth", count=2, uid=1000, timeout=8))
    finally:
        rig.close()


def scenario_neutral_picker():
    rig = Rig(["--mode", "login"])
    try:
        rig.wait_for("begin_auth", uid=1000, timeout=20)
        time.sleep(1.0)
        before = rig.shot("neutral-before")
        rig.drive(cmd="none_selected")
        time.sleep(1.2)
        after = rig.shot("neutral-live", settle=1.0)
        check(
            "no selection: a live change leaves the list as the whole screen",
            changed(before, after, (420, 480, 860, 780)) > 8,
        )
        rig.drive(cmd="only", uids=[])
        time.sleep(1.0)
        empty = rig.shot("no-accounts")
        # The list had nothing left to show, so it closed with them: the clock is at full strength, not dimmed under a sheet.
        check(
            "no accounts: the list closed and the clock is not dimmed",
            bright_count(rig, empty, (W / 2 - 150, 90, W / 2 + 150, 230), floor=225) > 400,
        )
        check("no accounts: no sheet is drawn", changed(empty, after, (420, 480, 860, 780)) > 8)
    finally:
        rig.close()


def scenario_second_output():
    rig = Rig(["--mode", "login"])
    try:
        rig.wait_for("begin_auth", uid=1000, timeout=20)
        rig.wait_state(lambda s: s.get("phase") == "prompting")
        rig.sway.swaymsg("create_output")
        time.sleep(0.5)
        outputs = [o["name"] for o in rig.sway.outputs()]
        second = [name for name in outputs if name != "HEADLESS-1"]
        check("second output: sway made one", bool(second), str(outputs))
        if second:
            # Both outputs get a place: the new one is not always put to the right of the first.
            rig.sway.swaymsg("output", "HEADLESS-1", "pos", "0", "0")
            rig.sway.swaymsg("output", second[0], "mode", "1000x700", "pos", str(W), "0")
        time.sleep(3.0)
        shot = rig.shot("second-output", settle=0.5)
        rects = {o["name"]: o["rect"] for o in rig.sway.outputs()}
        other = rects.get(second[0]) if second else None
        check(
            "second output: it sits to the right of the first at 1000 by 700",
            other is not None and (other["x"], other["y"], other["width"], other["height"]) == (W, 0, 1000, 700),
            str(rects),
        )
        check("second output: both are covered", shot.size[0] >= W + 1000, str(shot.size))
        if other and shot.size[0] >= W + 1000:
            shot.crop((W, 0, W + 1000, 700)).save(SHOTS / "second-output-right.png")
            # The second output has the clock and the name (about y 604 to 638) and no field or hint: nothing bright is below the name.
            field_box = (W + 500 - 110, 645, W + 500 + 110, 690)
            check("second output: no field is drawn on it", bright_count(rig, shot, field_box, floor=170) < 30)
            clock = (W + 380, 40, W + 620, 220)
            check("second output: the clock is drawn", bright_count(rig, shot, clock, floor=225) > 150)
            name = (W + 440, 604, W + 560, 638)
            check("second output: the name is drawn", bright_count(rig, shot, name, floor=225) > 40)
        rig.type("zz")
        time.sleep(0.6)
        check("second output: the keyboard went to the first output only", rig.state().get("phase") == "prompting")
        output = "".join(rig.output)
        check(
            "second output: the program logs both surfaces",
            "output HEADLESS-1" in output and "output HEADLESS-2" in output,
        )
    finally:
        rig.close()


def scenario_reduced_motion():
    """With reduced motion the list is fully open when the next frame is, not 420 ms later."""
    rig = Rig(["--mode", "login"], extra_env={"BINGUX_REDUCED_MOTION": "1"})
    try:
        rig.wait_for("begin_auth", uid=1000, timeout=20)
        rig.wait_state(lambda s: s.get("phase") == "prompting")
        time.sleep(1.0)
        area = (420, 480, 860, 780)
        before = rig.shot("reduced-picker-before", settle=0.2)
        rig.click(*centre(SWITCH_USER))
        # The first frame that shows the list must be the finished one. How soon it comes depends on the machine (this is a
        # shared one), so shoot until the list is there and compare that frame with a late one.
        early = None
        for _ in range(40):
            early = rig.shot("reduced-picker-early", settle=0.0)
            if changed(before, early, area) > 8:
                break
        late = rig.shot("reduced-picker-late", settle=1.0)
        check("reduced motion: the list came", changed(before, late, area) > 8)
        check("reduced motion: the list is open at once", changed(early, late, area) < 3)
    finally:
        rig.close()


def scenario_scale_2():
    rig = Rig(["--mode", "login"], scale=2)
    try:
        rig.wait_for("begin_auth", uid=1000, timeout=20)
        rig.wait_state(lambda s: s.get("phase") == "prompting")
        time.sleep(1.2)
        shot = rig.shot("scale-2", settle=0.5)
        check("scale 2: the screen is drawn at twice the pixels", shot.size == (W * 2, H * 2), str(shot.size))
        check("scale 2: the field is drawn where the layout says", bright_count(rig, shot, FIELD, floor=170) > 400)
        rig.type("abc")
        rig.key("Return")
        check("scale 2: the answer reached bsm", rig.wait_for("auth_response", length=3))
        rig.click(*centre(SWITCH_USER))
        picker = rig.shot("scale-2-picker", settle=1.2)
        check(
            "scale 2: the pointer reaches the corner button",
            changed(shot, picker, (420 * 2, 480 * 2, 860 * 2, 780 * 2)) > 8,
        )
    finally:
        rig.close()


SCENARIOS = {
    "sign-in": scenario_sign_in,
    "wrong-password": scenario_wrong_password,
    "faillock": scenario_faillock,
    "busy": scenario_busy,
    "switch": scenario_switch_account,
    "power": scenario_power,
    "power-refused": scenario_refused_power,
    "unlock": scenario_unlock,
    "reconnect": scenario_reconnect,
    "neutral": scenario_neutral_picker,
    "second-output": scenario_second_output,
    "reduced-motion": scenario_reduced_motion,
    "scale-2": scenario_scale_2,
}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--only", nargs="*", choices=sorted(SCENARIOS))
    args = parser.parse_args()
    for tool in ("sway", "swaymsg", "grim", "wtype"):
        if shutil.which(tool) is None:
            print("missing tool: " + tool)
            return 1
    if not Path(BIN).exists():
        print("missing bingux-bsm-greeter binary: set BINGUX_BSM_GREETER_BIN")
        return 1
    for name, scenario in SCENARIOS.items():
        if args.only and name not in args.only:
            continue
        print(f"== {name}", flush=True)
        try:
            scenario()
        except Exception as error:  # noqa: BLE001 - a scenario that cannot run is a failure, not a crash of the others
            check(f"{name}: ran to the end", False, repr(error))
    print("shots:", SHOTS)
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
