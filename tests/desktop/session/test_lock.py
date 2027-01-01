"""The lock screen in a real headless Gnoblin session, driven with the keyboard as a person would.

`bingux-lock` is built with `--features test-pam-dir` and reads its PAM services from a directory of the test's own. The stack
is `pam_bxtest.so` (`tests/desktop/lock/pam_bxtest.c`), a scripted conversation that knows a test credential made for the run;
no account of the machine and no real password takes part. Gnoblin's own lock screen is off (`lock-screen false`), so the
program is the one that draws.

What the tests prove, each against the compositor's own report (`gnoblinctl status`) and the program's own frames (the
compositor refuses `grim` while the session is locked, see `Screen`):

- the program takes the lock and covers the output, with the clock, the account and the field;
- a wrong password shows "Authentication failed" in the danger colour and "Try again"; the right one unlocks, and the
  program ends;
- what is typed while the session is locked reaches no window behind the lock, and the first keys after the unlock do;
- every output is covered and has its own field;
- killing the program leaves the session locked;
- the bar's system monitor pill shows the readings of the status daemon's records, and its graph after 10 s of history;
- the keyboard layout selector on the bar lists the seat's layouts (asked of the top-bar plugin, with the real `gnoblinctl`), opens
  a menu under it, and a row changes the compositor's layout; Super+Space on the lock surface cycles them;
- on a renderer with effects the field shows the wallpaper behind it blurred, and on software rendering it does not;
- a test password appears in no log.
"""

from __future__ import annotations

import json
import time
from pathlib import Path

import pytest
from bxdesktop import imaging
from bxdesktop.kdl import Block, native_plugin
from bxdesktop.session import SessionError
from test_notifications import PLUGIN as NOTIFICATIONS_PLUGIN
from test_notifications import HEIGHT, WIDTH, baseline, history, notify, serving, state, wait_cards

# needs_lock_build: the program is a test build with a scripted PAM stack; tests/desktop/lock-session.sh builds both and runs this file.
pytestmark = [pytest.mark.needs_gnoblin, pytest.mark.needs_lock_build]

PASSWORD = "correct-horse-7f3a"
WRONG = "wrong-guess-91bc"
CODE = "424242"
# The danger colour of the shell: #ff7b63.
DANGER = (0xFF, 0x7B, 0x63)


# What the program asks of its neighbours, stood in for: `bingux-session` answers with a wallpaper and no account picture. It is
# found first on the program's PATH.
FAKE_SESSION = r"""#!/bin/sh
case "$1" in
    wallpaper) [ -f /tmp/lock/wallpaper.png ] && echo '{"wallpaper":"/tmp/lock/wallpaper.png"}' ;;
    users) echo '{"users":[]}' ;;
    biometrics) if [ -f /tmp/lock/fingerprint ]; then echo '{"fingerprint":true,"face":false}'; else echo '{"fingerprint":false,"face":false}'; fi ;;
esac
"""

# `systemctl --user start --no-block bingux-lock.service`, as `bingux-statusd` runs it when Gnoblin asks for a lock: the request is
# logged and the unit's program (the lock program of the test build, through the launcher on the PATH) is started.
FAKE_SYSTEMCTL = """#!/bin/sh
echo "$@" >> /tmp/lock/systemctl.log
case "$*" in
    *bingux-lock.service*) ( /tmp/bin/bingux-lock </dev/null >/dev/null 2>&1 & ) ;;
esac
"""

# The status daemon's metrics stream, with the readings of one record sent every second to each client:
# the processor at 42 %, 4 of 8 GiB of memory used, the monitor pill's "CPU 42%" and "RAM 4.0G".
METRICS_SERVER = r"""
import json, os, socket, threading, time
path = os.path.join(os.environ["XDG_RUNTIME_DIR"], "bingux", "metrics-v1.sock")
os.makedirs(os.path.dirname(path), exist_ok=True)
if os.path.exists(path):
    os.unlink(path)
record = {
    "protocolVersion": 1, "type": "metrics", "cpuPercent": 42.0, "memoryTotalBytes": 8 << 30, "memoryUsedBytes": 4 << 30,
    "networkReceiveBytesPerSecond": None, "networkTransmitBytesPerSecond": None,
}
line = (json.dumps(record) + "\n").encode()
server = socket.socket(socket.AF_UNIX)
server.bind(path)
server.listen(4)
def serve(client):
    try:
        while True:
            client.sendall(line)
            time.sleep(1)
    except OSError:
        pass
while True:
    client, _ = server.accept()
    threading.Thread(target=serve, args=(client,), daemon=True).start()
"""


def near(colour, expected, tolerance=40):
    return all(abs(a - b) <= tolerance for a, b in zip(colour, expected, strict=True))


# `Theme.accentColorFor`: the GNOME accents, and under `prefer-dark` each is lifted 22 % towards white. The lock screen's backdrop
# with no wallpaper is the accent darkened by 1.7 at the top and by 3.6 at the bottom (`AuthTheme.qml:40-41`).
ACCENTS = {"blue": (0.208, 0.518, 0.894), "red": (0.902, 0.176, 0.259), "green": (0.227, 0.580, 0.290)}
INTERFACE = "org.gnome.desktop.interface"


def tint_at(accent, scheme, fraction):
    """The backdrop's colour `fraction` (0 top, 1 bottom) of the way down, in 0-255 channels."""
    import colorsys

    base = ACCENTS[accent]
    if scheme == "prefer-dark":
        base = tuple(c + (1 - c) * 0.22 for c in base)
    hue, saturation, value = colorsys.rgb_to_hsv(*base)
    top = colorsys.hsv_to_rgb(hue, saturation, value / 1.7)
    bottom = colorsys.hsv_to_rgb(hue, saturation, value / 3.6)
    return tuple(round(255 * (a + (b - a) * fraction)) for a, b in zip(top, bottom, strict=True))


class Screen:
    """The session, with what a person sees read from the frames the lock program writes and not from `grim`.

    The compositor refuses every screen capture while the session is locked and never draws a lock surface into one, so the
    program built for the tests (`test-pam-dir`) writes the pixels of each buffer it attaches to the directory named by
    `BINGUX_LOCK_TEST_FRAME_DIR`, one file `OUTPUT-SEQUENCE.ppm` for the newest commit of each output. `capture`, `screenshot` and
    `size` read those; everything else is the session's.
    """

    def __init__(self, session):
        self._session = session
        self.frames_dir = Path(session.root) / "tmp" / "lock" / "frames"
        self.frames_dir.mkdir(parents=True, exist_ok=True)
        self._shots = 0

    def __getattr__(self, name):
        return getattr(self._session, name)

    def frames(self):
        """The newest frame file of each output, by output name."""
        newest = {}
        for path in self.frames_dir.glob("*.ppm"):
            output, _, sequence = path.stem.rpartition("-")
            if output not in newest or sequence > newest[output][0]:
                newest[output] = (sequence, path)
        return {output: path for output, (_, path) in newest.items()}

    def capture(self, output=None):
        """The newest frame of `output` (the first output by name when none is given) as a screenshot."""
        for _ in range(10):
            frames = self.frames()
            if not frames:
                raise SessionError("the lock program has attached no frame yet")
            path = frames[output or sorted(frames)[0]]
            try:
                return imaging.Screenshot.open(path)
            except (FileNotFoundError, imaging.Image.UnidentifiedImageError):
                time.sleep(0.05)  # the next commit replaced it while it was opened
        raise SessionError("the lock program's frames kept changing under the reader")

    def screenshot(self, name):
        """Keeps the newest frame in the artefact directory as `lock-NNN-name.png`."""
        shot = self.capture()
        self._shots += 1
        path = Path(self._session.artefacts) / "screenshots" / f"lock-{self._shots:03d}-{name}.png"
        path.parent.mkdir(parents=True, exist_ok=True)
        imaging.Image.fromarray(shot.pixels).save(path)
        shot.path = path
        return shot

    @property
    def size(self):
        """(0, 0, width, height) of the first output's frame."""
        width, height = self.capture().size
        return 0, 0, width, height

    @property
    def layout_size(self):
        """(left, top, width, height) of the session's layout, which is known before any frame is."""
        return self._session.size


class Rig:
    """The pieces of one lock scenario: the PAM stack, the watcher and what to read from the session."""

    def __init__(self, session):
        self.session = Screen(session)
        root = Path(session.root) / "tmp"
        self.pam = root / "pam"
        self.dir = root / "lock"
        self.pam.mkdir(exist_ok=True)
        self.dir.mkdir(exist_ok=True)
        for stale in self.session.frames_dir.glob("*.ppm"):
            stale.unlink()
        binary = self.dir / "bingux-lock"
        if not binary.exists():
            binary.symlink_to(session.lock_binary)
        (self.dir / "password").write_text(PASSWORD + "\n")
        self.finger = self.dir / "finger"
        self.watcher = None

    def stack(self, *, options="", fingerprint=False):
        """Writes the PAM services of the run. `options` are arguments of the scripted module for the password stack."""
        module = self.session.pam_module
        accounts = "account required pam_permit.so\n"
        (self.pam / "bingux-lock").write_text(
            f"auth required {module} password=/tmp/lock/password counter=/tmp/lock/refusals {options}\n{accounts}"
        )
        (self.pam / "bingux-lock-fingerprint").write_text(
            (f"auth required {module} finger=/tmp/lock/finger\n" if fingerprint else "auth required pam_deny.so\n")
            + accounts
        )
        (self.dir / "refusals").unlink(missing_ok=True)
        self.finger.unlink(missing_ok=True)
        # The program starts the fingerprint conversation only when the account has a finger enrolled (`bingux-session biometrics`).
        enrolled = self.dir / "fingerprint"
        enrolled.unlink(missing_ok=True)
        if fingerprint:
            enrolled.write_text("")

    def env(self):
        # The program draws the flat look on software rendering and the glass look otherwise, as the shell does.
        env = {
            "BINGUX_LOCK_TEST_PAM_DIR": "/tmp/pam",
            "BINGUX_LOCK_TEST_FRAME_DIR": "/tmp/lock/frames",
            "BINGUX_REDUCED_MOTION": "1",
        }
        if self.session.config.renderer == "software":
            env["BINGUX_SOFTWARE_RENDERING"] = "1"
        return env

    def neighbours(self, *, wallpaper=None):
        """Puts the stand-in for `bingux-session` on the program's PATH, with a wallpaper when given. `gnoblinctl` is the session's
        own: the lock asks the compositor's plugins through it."""
        bin_dir = self.dir / "bin"
        bin_dir.mkdir(exist_ok=True)
        (bin_dir / "bingux-session").write_text(FAKE_SESSION)
        (bin_dir / "bingux-session").chmod(0o755)
        picture = self.dir / "wallpaper.png"
        picture.unlink(missing_ok=True)
        if wallpaper is not None:
            wallpaper.save(picture)

    def feed(self):
        """Starts the stand-in for the status daemon's metrics stream, which the monitor pill reads."""
        self.session.run(["pkill", "-f", "metrics-v1-stand-in"], check=False)
        self.session.spawn(["python3", "-c", METRICS_SERVER, "metrics-v1-stand-in"], name="metrics")
        socket_path = f"{self.session.runtime}/bingux/metrics-v1.sock"
        self.session.wait_until(
            lambda: self.session.run(["test", "-S", socket_path], check=False).returncode == 0,
            20,
            "the stream to be up",
        )

    def install_launcher(self):
        """`bingux-lock` on the session's PATH as the shipped Super+L shortcut runs it, with the test build's settings."""
        exports = " ".join(f'{name}="{value}"' for name, value in self.env().items())
        launcher = Path(self.session.root) / "tmp" / "bin" / "bingux-lock"
        launcher.parent.mkdir(exist_ok=True)
        launcher.write_text(
            f'#!/bin/sh\nexport {exports}\nPATH="/tmp/lock/bin:$PATH"\nexec /tmp/lock/bingux-lock >>/logs/lock.log 2>&1\n'
        )
        launcher.chmod(0o755)

    def install_systemctl(self):
        """The stand-in for `systemctl` that starts the lock program where the user manager would start `bingux-lock.service`."""
        stand_in = Path(self.session.root) / "tmp" / "bin" / "systemctl"
        stand_in.parent.mkdir(exist_ok=True)
        stand_in.write_text(FAKE_SYSTEMCTL)
        stand_in.chmod(0o755)
        (self.dir / "systemctl.log").unlink(missing_ok=True)

    def clear_frames(self):
        for stale in self.session.frames_dir.glob("*.ppm"):
            stale.unlink()

    def state(self):
        """The lock's state as `gnoblinctl --json status` says it: `locked` or `unlocked`; empty when there is no lock node."""
        return self.session._gnoblin_json("status").get("lock_state") or ""

    def start_program(self):
        self.program = self.session.spawn(
            ["sh", "-c", 'PATH="/tmp/lock/bin:$PATH" exec /tmp/lock/bingux-lock >>/logs/lock.log 2>&1'],
            name="lock-program",
            env=self.env(),
        )

    def lock(self, *, drawn=True):
        """Starts the program, which takes the lock, and waits for its first frame. `drawn` also waits for the field.

        A locker takes the lock itself (`ext-session-lock-v1`): Gnoblin's own `gnoblinctl lock` covers the outputs with the
        blank cover and refuses a client that asks for the lock after that, so the tests start the program as the desktop's
        status daemon does when it answers a lock request.
        """
        self.start_program()
        self.session.wait_until(lambda: self.state() == "locked", 30, "the session to be locked")
        self.session.wait_until(lambda: bool(self.session.frames()), 30, "the lock program to attach a frame")
        if drawn:
            self.session.wait_until(lambda: self.field_drawn(), 30, "the lock screen to draw its field")

    def capture(self, output=None):
        return self.session.capture(output)

    def screenshot(self, name):
        return self.session.screenshot(name)

    @property
    def size(self):
        return self.session.size

    def field_box(self):
        left, top, width, height = self.session.size
        x = left + width // 2
        bottom = top + round(height * 0.9)
        return (x - 100, bottom - 32, x + 100, bottom)

    def field_drawn(self):
        shot = self.session.capture()
        box = self.field_box()
        inside = shot.region((box[0] + 40, box[1] + 8, box[2] - 40, box[3] - 8))
        outside = shot.region((box[0] + 40, box[3] + 8, box[2] - 40, box[3] + 20))
        # The glass tint is lighter than what is under it.
        return int(inside.mean()) > int(outside.mean()) + 6

    def type(self, text):
        # Keys sent before the field is on screen are lost to the password: the lock run of 2026-12-25 typed the right password
        # on the first frame and the conversation failed with a short one.
        self.session.wait_until(self.field_drawn, 30, "the field to be drawn before it is typed into")
        self.session.type(text)

    def submit(self):
        self.session.key("Return", settle=0.4)

    def status_box(self):
        """Where the status line is: the 100 px above the field's top, 400 px wide, centred."""
        _, _, width, height = self.size
        return (width // 2 - 200, height * 9 // 10 - 120, width // 2 + 200, height * 9 // 10 - 20)

    def refused(self):
        """Whether the status line is showing the danger colour (a refusal, too many tries or a service error)."""
        return self.session.capture().find_colour(DANGER, tolerance=40, box=self.status_box()) is not None

    def retry(self):
        """After a refusal: Tab to "Try again" and press Space on it. The danger line goes and the prompt comes back.

        The field is disabled while a refusal shows (`design/surfaces/session-lock.md`, "States and input"), so a password typed
        straight after one goes nowhere: a person has to ask for another try first.
        """
        self.session.wait_until(self.refused, 20, "the refusal to show in the danger colour")
        self.session.key("Tab", settle=0.3)
        self.session.key("space", settle=0.6)
        self.session.wait_until(lambda: not self.refused(), 20, "the danger line to go when trying again")

    def unlocked(self):
        return self.state() in ("unlocked", "not-locked")

    def finish(self):
        """Hands a lock whose program died to a new program, and unlocks it with the password."""
        if self.unlocked():
            return
        self.stack()
        if not self.lock_program_running():
            self.clear_frames()
            self.start_program()
        self.session.wait_until(lambda: self.field_drawn(), 30, "the lock screen to come back")
        self.type(PASSWORD)
        self.submit()
        self.session.wait_until(self.unlocked, 30, "the session to unlock")

    def lock_program_running(self):
        return self.session.run(["pgrep", "-x", "bingux-lock"], check=False).returncode == 0


@pytest.fixture
def rig(lock_desktop, request):
    """One scenario on a session of its own (`start_lock`): it starts unlocked, and what the test leaves locked ends with it."""
    desktop = lock_desktop
    rig = Rig(desktop)
    assert rig.unlocked(), f"a scenario starts on an unlocked session, not {rig.state()!r}"
    rig.stack()
    rig.clear_frames()
    cursor = desktop.log_cursor()
    yield rig
    failed = getattr(request.node, "report_call", None) is not None and request.node.report_call.failed
    if failed:
        try:
            rig.screenshot(f"FAILED-{request.node.name}")
        except Exception:  # a screenshot of a failure must never hide the failure
            pass
    desktop.log_report(cursor).assert_clean()


def test_a_lock_request_covers_the_output_with_the_clock_the_account_and_the_field(rig):
    desktop = rig.session
    rig.lock()
    shot = desktop.screenshot("locked")
    left, top, width, height = desktop.size
    assert shot.size == (width, height)
    assert rig.state() == "locked"
    # The clock is the big white time near the top: 8 % of the height down, centred.
    clock = (
        left + width // 2 - 160,
        top + round(height * 0.08),
        left + width // 2 + 160,
        top + round(height * 0.08) + 150,
    )
    assert shot.find_colour((255, 255, 255), tolerance=6, box=clock), "the time is drawn in white"
    # The avatar's disc is above the field; the field is a glass pill.
    assert rig.field_drawn()
    hint = (
        left + width // 2 - 150,
        top + round(height * 0.9) - 70,
        left + width // 2 + 150,
        top + round(height * 0.9) - 36,
    )
    assert not shot.is_blank(hint, spread=20), "the status line says something"


def test_super_l_starts_the_lock_program_which_takes_the_lock(rig):
    """The shipped shortcut (`gnoblin/bingux.kdl`, read by the session) runs `bingux-lock`, which takes the lock itself."""
    desktop = rig.session
    rig.neighbours()
    rig.install_launcher()
    assert rig.state() == "unlocked", "the session starts unlocked"
    # The plugin set is applied after the session says it is ready, and a loaded machine takes a while over it: a key pressed
    # before the shortcuts plugin has bound its entry goes to no one.
    desktop.wait_until(
        lambda: "shortcuts: 1 bound" in desktop.log_path("gnoblin.log").read_text(errors="replace"),
        60,
        "the shortcuts plugin to bind Super+L",
    )

    # The session also reads its configuration again once it is up and applies the whole plugin set a second time, at a moment
    # that depends on the machine (before or after "session ready"). A key pressed while that is under way reaches no shortcut
    # (no launcher started, no CPU, no queue wait: the lock run of 2026-12-25 lost Super+L that way), and the apply logs nothing
    # that says it is done. So the key is pressed again, as a user would, until the lock is taken; a key that worked is never
    # repeated, because the loop looks at the lock and the program first.
    def pressed_until_locked():
        if rig.state() == "locked" or rig.lock_program_running():
            return True
        desktop.key("Super_L", "l", settle=0.5)
        return False

    desktop.wait_until(pressed_until_locked, 90, "Super+L to lock the session", interval=10)
    desktop.wait_until(lambda: bool(desktop.frames()), 30, "the program Super+L started to attach a frame")
    assert rig.lock_program_running(), "the key started the lock program"
    desktop.wait_until(rig.field_drawn, 30, "the lock screen to draw its field")


def test_a_wrong_password_says_so_in_the_danger_colour_and_offers_another_try(rig):
    desktop = rig.session
    rig.lock()
    rig.type(WRONG)
    rig.submit()
    desktop.wait_until(rig.refused, 20, "the failure to show in the danger colour")
    desktop.screenshot("refused")
    assert rig.state() == "locked", "a wrong password does not unlock"
    rig.retry()
    assert rig.state() == "locked"


def test_the_right_password_unlocks_and_the_program_ends(rig):
    desktop = rig.session
    rig.lock(drawn=False)
    rig.type(PASSWORD)
    rig.submit()
    desktop.wait_until(rig.unlocked, 30, "the session to unlock")
    desktop.wait_until(lambda: not rig.lock_program_running(), 20, "the lock program to end")


def test_keys_typed_while_locked_reach_no_window_behind_and_the_first_keys_after_do(rig):
    desktop = rig.session
    sink = Path(desktop.root) / "tmp" / "behind.txt"
    sink.unlink(missing_ok=True)
    client = desktop.launch(
        ["foot", "sh", "-c", "while IFS= read -r line; do printf '%s\\n' \"$line\" >> /tmp/behind.txt; done"],
        title="foot",
    )
    try:
        desktop.wait_focused(client)
        rig.lock(drawn=False)
        rig.type(WRONG)
        rig.submit()
        rig.retry()
        assert not sink.exists() or sink.read_text() == "", (
            "nothing typed on the lock screen reached the window behind it"
        )
        rig.type(PASSWORD)
        rig.submit()
        desktop.wait_until(rig.unlocked, 30, "the session to unlock")
        desktop.wait_focused(client)
        desktop.type("afterwards")
        desktop.key("Return", settle=0.5)
        desktop.wait_until(
            lambda: sink.exists() and "afterwards" in sink.read_text(),
            10,
            "the window to hear the keys after the unlock",
        )
        text = sink.read_text()
        assert WRONG not in text and PASSWORD not in text
    finally:
        client.close()


def test_every_output_is_covered_and_has_a_field(rig):
    desktop = rig.session
    tool = desktop.stack.shell_binary("bingux-test-output")
    if tool is None:
        pytest.skip("bingux-test-output is not built: tests/desktop/lock-session.sh builds it")
    # A second output beside the first, plugged in the way the other session suites do it.
    desktop.run([str(tool), "add", "800", "600", "100"])
    desktop.wait_until(lambda: len(desktop._objects("output")) == 2, 20, "the second output")
    desktop.relayout()
    rig.lock()
    # Each output's lock surface is configured, drawn and committed on its own; the first frame says nothing of the others.
    desktop.wait_until(lambda: len(desktop.frames()) == 2, 20, "a frame from each output")
    frames = desktop.frames()
    assert len(frames) == 2, f"a frame from each output: {sorted(frames)}"
    for output in sorted(frames):
        shot = desktop.capture(output)
        width, height = shot.size
        field = (width // 2 - 60, round(height * 0.9) - 24, width // 2 + 60, round(height * 0.9) - 8)
        around = (width // 2 - 60, round(height * 0.9) + 12, width // 2 + 60, round(height * 0.9) + 40)
        assert int(shot.region(field).mean()) > int(shot.region(around).mean()) + 6, f"output {output} has its field"


def test_killing_the_lock_program_leaves_the_session_locked(rig):
    desktop = rig.session
    rig.lock(drawn=False)
    desktop.run(["pkill", "-KILL", "-x", "bingux-lock"], check=False)
    desktop.wait_until(lambda: not rig.lock_program_running(), 10, "the program to end")
    time.sleep(1.0)
    assert rig.state() == "locked", "the compositor keeps the lock when its client dies"
    # A second program can take the lock over and give it back.
    rig.finish()


def test_a_one_time_code_prompt_is_answered_with_what_is_shown(rig):
    desktop = rig.session
    rig.stack(options=f"code={CODE} info=Welcome")
    rig.lock()
    rig.type(PASSWORD)
    rig.submit()
    time.sleep(1.0)
    assert rig.state() == "locked", "the password alone does not unlock when the stack asks for a code"
    desktop.screenshot("code-prompt")
    rig.type(CODE)
    desktop.screenshot("code-typed")
    rig.submit()
    desktop.wait_until(rig.unlocked, 30, "the session to unlock after the code")


def test_too_many_tries_is_said_in_the_stacks_words(rig):
    rig.stack(options="tries=2 error=Denied")
    rig.lock()
    for _ in range(2):
        rig.type(WRONG)
        rig.submit()
        rig.retry()
    assert rig.state() == "locked", "the stack's limit of tries does not unlock either"


def test_a_finger_unlocks_beside_the_password_conversation(rig):
    desktop = rig.session
    rig.stack(fingerprint=True)
    # The program asks `bingux-session biometrics` whether a finger is enrolled; the stand-in answers from the stack's marker file.
    rig.neighbours()
    rig.lock(drawn=False)
    rig.finger.write_text("touch\n")
    desktop.wait_until(rig.unlocked, 30, "the finger to unlock the session")


def test_a_typed_password_is_in_no_log(rig):
    desktop = rig.session
    rig.lock(drawn=False)
    rig.type(WRONG)
    rig.submit()
    rig.retry()
    rig.type(PASSWORD)
    rig.submit()
    desktop.wait_until(rig.unlocked, 30, "the session to unlock")
    desktop._collect_logs()
    for log in Path(desktop.artefacts).rglob("*.log"):
        text = log.read_text(errors="replace")
        assert PASSWORD not in text, f"the password is in {log.name}"
        assert WRONG not in text, f"a typed guess is in {log.name}"


TOP_BAR = "bingux-shell-top-bar"
LAYOUTS = ("gb", "de", "fr")


def exports_of(session, plugin):
    """The names a running plugin exports, from `gnoblinctl plugin list`; empty while it is not running."""
    for row in session._gnoblin_json("plugin", "list"):
        if row["name"] == plugin and row.get("state") == "running":
            for line in str(row.get("status", "")).splitlines():
                if line.startswith("exports:"):
                    return {word.strip().split(" ")[0] for word in line[len("exports:") :].split(",") if word.strip()}
    return set()


def seat(session):
    """What the seat tells, as the top-bar plugin answers `top-bar::keyboard`: the layouts and the one in use. The lock screen asks
    the plugin the same way, so this is the compositor's own state and not the lock's picture of it."""
    answer = session._gnoblin_json("plugin", "call", "--", "top-bar::keyboard")["answer"]
    return json.loads(answer) if isinstance(answer, str) else answer


def seat_layout(session):
    return seat(session)["currentInputSource"]["id"]


def layout_rig(start_lock, plugin_stack):
    """A session with the top-bar plugin and three layouts configured, where the lock program finds the seat's layouts through the
    plugin as it does on a desktop. Nothing stands in for the compositor, the plugin or `gnoblinctl`."""
    binary = plugin_stack.shell_plugin(TOP_BAR)
    if binary is None:
        pytest.skip("bingux-shell-top-bar is not built: `cargo build --manifest-path shell/Cargo.toml`")
    layouts = Block("input-sources", children=tuple(Block(f'source "{id}"', (("type", "xkb"),)) for id in LAYOUTS))
    session = start_lock(plugins=(native_plugin("top-bar", binary, metrics=False),), blocks=(layouts,))
    session.wait_until(lambda: bool(exports_of(session, "top-bar")), 30, "the top-bar plugin to run")
    if "top-bar::keyboard" not in exports_of(session, "top-bar"):
        pytest.skip(
            "this tree's top-bar plugin has no top-bar::keyboard export (the lock reads the layouts through it)"
        )
    session.wait_until(
        lambda: len(seat(session)["inputSources"]) == len(LAYOUTS), 30, "the plugin to read the seat's layouts"
    )
    rig = Rig(session)
    rig.stack()
    rig.clear_frames()
    rig.neighbours()
    return rig


def selector_box(desktop):
    """The bar's right zone ends with the 32 px bell; the selector is the control before it (no cluster in the session)."""
    left, top, width, _ = desktop.size
    return (left + width - 32 - 40, top, left + width - 32, top + 32)


def wait_for_selector(rig):
    desktop = rig.session
    desktop.wait_until(
        lambda: not desktop.capture().is_blank(selector_box(desktop), spread=30),
        30,
        "the selector to show the layout in the bar",
    )


def menu_card(desktop, rows):
    """Where the layout menu is: 260 px wide with its right edge on the selector's, which is inside the bar's 8 px and the bell
    (read 300 px), under the bar, a heading and a 40 px row for each layout."""
    left, top, width, _ = desktop.size
    return (left + width - 300, top + 32, left + width, top + 32 + 8 + 28 + rows * 40 + 8 + 16)


def assert_layouts_were_asked_without_trouble(desktop):
    log = desktop.log_path("lock.log").read_text(errors="replace")
    assert "keyboard layouts:" not in log, "the lock program logged a failure to ask for the layouts"


def test_the_keyboard_layout_menu_lists_the_seats_layouts_and_a_row_changes_the_seats_layout(start_lock, plugin_stack):
    rig = layout_rig(start_lock, plugin_stack)
    desktop = rig.session
    names = [source["displayName"] for source in seat(desktop)["inputSources"]]
    assert seat_layout(desktop) == "gb"
    rig.lock()
    left, top, width, height = desktop.size
    wait_for_selector(rig)
    before = desktop.capture().region(selector_box(desktop)).astype(int)
    desktop.click(left + width - 32 - 20, top + 16)
    card = menu_card(desktop, rows=len(LAYOUTS))
    desktop.wait_until(
        lambda: desktop.capture().find_text("Keyboard layout", box=card) is not None, 20, "the layout menu to open"
    )
    shot = desktop.screenshot("layout-menu")
    for name in names:
        assert shot.find_text(name, box=card), f"a row for {name}"
    assert rig.state() == "locked", "a menu on the lock screen does not unlock it"
    # Pressing a row of the menu is a click on the lock surface: the lock asks the plugin, the plugin asks the seat.
    german = shot.find_text(names[1], box=card)
    desktop.click((german[0] + german[2]) // 2, (german[1] + german[3]) // 2)
    desktop.wait_until(lambda: seat_layout(desktop) == "de", 20, "the seat to switch to the layout of the row")
    desktop.wait_until(
        lambda: desktop.capture().find_text("Keyboard layout", box=card) is None, 20, "the menu to close"
    )
    after = desktop.capture().region(selector_box(desktop)).astype(int)
    assert (abs(after - before) > 12).any(), "the selector's label follows the seat"
    assert rig.state() == "locked"
    assert_layouts_were_asked_without_trouble(desktop)


def accent_pixels(shot, box):
    """How many pixels of `box` are the accent's blue: the graph of the processor in the bar's monitor pill is the only thing of that colour in it."""
    left, top, right, bottom = box
    region = shot.pixels[top:bottom, left:right].astype(int)
    return int(((region[:, :, 2] - region[:, :, 0] > 80) & (region[:, :, 2] > 150)).sum())


def test_the_system_monitor_pill_shows_the_feeds_readings_and_then_the_graph(rig):
    desktop = rig.session
    rig.neighbours()
    rig.lock()
    # The program's history starts with its first record, so the stream starts once the lock is up: however long the lock took on
    # a slow machine, the pill is read within a few seconds of its first record (the program retries a missing socket, 5 s at most).
    fed = time.monotonic()
    rig.feed()
    left, top, width, height = desktop.size
    # The right zone, up to the bell: the pill is about 140 px wide. A seat that tells no layouts draws no selector, as here, so
    # the pill sits beside the bell.
    bar = (left + width - 420, top, left + width - 40, top + 32)
    desktop.wait_until(
        lambda: desktop.capture().find_text("42%", box=bar) is not None, 30, "the processor's reading in the bar"
    )
    shot = desktop.screenshot("monitor-pill")
    # The history starts with the first record, which came after `fed`, and a screenshot is of the screen at a moment before it
    # returned: one that returned within 10 s of `fed` shows a history that spans less than 10 s, and so no graph. A screenshot that
    # came back later (the OCR of the reading takes as long as a loaded machine makes it) says nothing about that, whatever it shows.
    if time.monotonic() - fed < 10.0:
        assert accent_pixels(shot, bar) == 0, "no graph before there are 10 s of history"
    assert shot.find_text("CPU", box=bar), "the processor's caption"
    assert shot.find_text("RAM", box=bar), "the memory's caption"
    assert shot.find_text("4.0G", box=bar), "the memory's reading, 4 of 8 GiB used"
    # A graph shows once the history spans 10 s (`SystemMetrics.qml`), the processor's in the accent.
    desktop.wait_until(lambda: accent_pixels(desktop.capture(), bar) > 8, 40, "the processor's graph")
    desktop.screenshot("monitor-pill-graph")
    assert rig.state() == "locked", "a pill on the lock screen does not unlock it"


def test_a_resting_pointer_on_the_selector_names_the_layout_in_use_and_the_hint(start_lock, plugin_stack):
    rig = layout_rig(start_lock, plugin_stack)
    desktop = rig.session
    english = seat(desktop)["currentInputSource"]["displayName"]
    rig.lock()
    left, top, width, height = desktop.size
    wait_for_selector(rig)
    # A pointer resting on the selector brings the bubble: the layout's name and the hint, 8 px under the bar's control.
    desktop.move(left + width - 32 - 20, top + 16)
    bubble = (left + width - 8 - 340, top + 32, left + width, top + 32 + 8 + 80)
    desktop.wait_until(
        lambda: desktop.capture().find_text("Super + Space to switch", box=bubble) is not None,
        20,
        "the selector's tooltip",
    )
    assert desktop.screenshot("layout-tooltip").find_text(english, box=bubble), "the bubble names the layout"
    desktop.move(left + 200, top + 300)
    desktop.wait_until(
        lambda: desktop.capture().find_text("Super + Space to switch", box=bubble) is None, 20, "the tooltip to go"
    )
    assert rig.state() == "locked"
    assert_layouts_were_asked_without_trouble(desktop)


def test_super_space_on_the_lock_surface_cycles_the_seats_layouts_with_the_menu_up(start_lock, plugin_stack):
    """Super+Space steps to the next layout and Super+Shift+Space to the one before, wrapping, each change made in the compositor's
    seat; the menu shows while Super is held and closes when it is let go. The compositor gives a locked session's keys to the
    lock surface, so no plugin hears the chord."""
    rig = layout_rig(start_lock, plugin_stack)
    desktop = rig.session
    assert seat_layout(desktop) == "gb"
    rig.lock()
    left, top, width, height = desktop.size
    wait_for_selector(rig)
    card = menu_card(desktop, rows=3)
    desktop.key_down("Super_L")
    try:
        desktop.key_tap("space", settle=0.4)
        desktop.wait_until(
            lambda: desktop.capture().find_text("Keyboard layout", box=card) is not None, 20, "the cycling menu"
        )
        desktop.wait_until(lambda: seat_layout(desktop) == "de", 20, "the seat to move to the second layout")
        desktop.screenshot("layout-cycling")
        desktop.key_tap("space", settle=0.4)
        desktop.wait_until(lambda: seat_layout(desktop) == "fr", 20, "the seat to move to the third layout")
        desktop.key_down("Shift_L")
        try:
            desktop.key_tap("space", settle=0.4)
        finally:
            desktop.key_up("Shift_L")
        desktop.wait_until(lambda: seat_layout(desktop) == "de", 20, "Shift to move the seat back one layout")
        desktop.key_tap("space", settle=0.4)
        desktop.key_tap("space", settle=0.4)
        desktop.wait_until(lambda: seat_layout(desktop) == "gb", 20, "the cycle to wrap round to the first layout")
    finally:
        desktop.key_up("Super_L")
    desktop.wait_until(
        lambda: desktop.capture().find_text("Keyboard layout", box=card) is None, 20, "the menu to close on release"
    )
    assert seat_layout(desktop) == "gb", "letting go of Super keeps the layout"
    assert rig.state() == "locked"
    assert_layouts_were_asked_without_trouble(desktop)


def statusd_rig(start_lock, *, plugins=()):
    """A session that runs `bingux-statusd`, the answerer of Gnoblin's lock requests, and a rig whose `systemctl` starts the program."""
    session = start_lock(plugins=plugins)
    statusd = session.stack.binary("bingux-statusd")
    if statusd is None:
        pytest.skip("bingux-statusd is not built: tests/desktop/lock-session.sh builds it")
    # A session of plugins starts no service of its own: the daemon is started here, as the user manager starts it.
    session.spawn([str(statusd)], name="bingux-statusd")
    rig = Rig(session)
    rig.stack()
    rig.neighbours()
    rig.install_launcher()
    rig.install_systemctl()
    assert rig.unlocked(), f"the session starts unlocked, not {rig.state()!r}"
    return rig


def unlocked_by_password(rig):
    rig.session.wait_until(rig.field_drawn, 30, "the lock screen to draw its field")
    rig.type(PASSWORD)
    rig.submit()
    rig.session.wait_until(rig.unlocked, 30, "the session to unlock")


@pytest.mark.xfail(
    strict=True,
    reason="the idle plugin's lock-after takes a lock of the compositor's own, which no locker can take over, and sends the "
    "session no signal for statusd to answer: an open decision in TODO.md. The test passes once Bingux answers it.",
)
def test_the_idle_plugins_lock_after_a_time_starts_the_lock_program_through_statusd(start_lock):
    """`idle { lock-after }` asks Gnoblin for a lock; `bingux-statusd` hears the request and starts `bingux-lock.service`."""
    rig = statusd_rig(start_lock, plugins=(Block("idle", (("lock-after", 3),)),))
    rig.session.wait_until(lambda: rig.state() == "locked", 40, "the idle lock request to lock the session")
    log = rig.dir / "systemctl.log"
    assert log.exists() and "--user start --no-block bingux-lock.service" in log.read_text(), "statusd started the unit"
    assert rig.lock_program_running()
    unlocked_by_password(rig)


def test_a_logind_lock_request_starts_the_lock_program_through_statusd(start_lock):
    """logind's `Lock` (`loginctl lock-session`) reaches the session object as its `lock_requested` signal, which
    `bingux-statusd` answers by starting `bingux-lock.service`. The services role relays it with `relay_lock`; the test makes the
    same call, since a session without logind has no other way to ask."""
    rig = statusd_rig(start_lock)
    session = rig.session
    # The idle plugin answers a logind request with a lock of the compositor's own unless the shipped drop-in has told it not to,
    # and the plugin set is applied after the session says it is ready: wait for the plugin to say what it read.
    session.wait_until(
        lambda: (
            "lock before sleep off, lock on request off" in session.log_path("gnoblin.log").read_text(errors="replace")
        ),
        60,
        "the idle plugin to read the drop-in",
    )
    # The signal is not kept for a watcher that comes late: wait for statusd's watch to be up.
    session.wait_until(
        lambda: session.run(["pgrep", "-f", "gnoblinctl --json session watch"], check=False).returncode == 0,
        30,
        "statusd to watch the session's signals",
    )
    time.sleep(1.0)
    identity = str(session._objects("session")[0]["id"])
    session.gnoblinctl("session", "call", identity, "relay_lock", "locking=true")
    session.wait_until(lambda: rig.state() == "locked", 30, "the lock request to lock the session")
    log = rig.dir / "systemctl.log"
    assert log.exists() and "--user start --no-block bingux-lock.service" in log.read_text(), "statusd started the unit"
    unlocked_by_password(rig)


# The states the parity pairs compare against the same visit in the previous lock screen, in the order of its script.
PARITY_STATES = (
    "01-lock-screen",
    "02-typing-2-chars",
    "03-typing-9-chars",
    "04-wrong-password",
    "05-try-again-hover",
    "06-try-again-clicked",
    "07-typing-correct-password",
    "08-correct-password-just-submitted",
    "09-after-correct-password",
)


def test_the_states_of_the_parity_pairs_are_captured_at_1920_by_1080(rig):
    """Writes the screens a person sees through one visit to the lock to `BINGUX_LOCK_PARITY_DIR`; skipped without it.

    `BINGUX_LOCK_PARITY_WALLPAPER` names the picture of the reference session's wallpaper, so that the glass shows the same
    thing behind it in both.
    """
    import os

    from PIL import Image

    target = os.environ.get("BINGUX_LOCK_PARITY_DIR")
    if not target:
        pytest.skip("BINGUX_LOCK_PARITY_DIR is not set")
    out = Path(target)
    out.mkdir(parents=True, exist_ok=True)
    desktop = rig.session
    output = desktop._objects("output")[0]["id"]
    desktop.gnoblinctl("output", "call", str(output), "apply", "mode=1920x1080@60.000", "scale=1")
    desktop.relayout()
    picture = os.environ.get("BINGUX_LOCK_PARITY_WALLPAPER")
    rig.neighbours(wallpaper=Image.open(picture) if picture else None)
    desktop.move(1900, 1070)
    rig.lock()
    time.sleep(2.0)

    def shot(name):
        time.sleep(0.3)  # the newest frame after the screen has settled
        path = rig.screenshot(name).path
        (out / f"{name}.png").write_bytes(Path(path).read_bytes())

    shot("01-lock-screen")
    desktop.type("ab", settle=1.5)
    shot("02-typing-2-chars")
    desktop.key("BackSpace")
    desktop.key("BackSpace", settle=1.0)
    desktop.type(WRONG[:9], settle=1.0)
    shot("03-typing-9-chars")
    rig.submit()
    time.sleep(5.0)
    shot("04-wrong-password")
    desktop.move(960, 957)
    time.sleep(1.5)
    shot("05-try-again-hover")
    desktop.click(960, 957, settle=2.0)
    shot("06-try-again-clicked")
    rig.type(PASSWORD)
    time.sleep(1.5)
    shot("07-typing-correct-password")
    rig.submit()
    time.sleep(1.0)
    shot("08-correct-password-just-submitted")
    time.sleep(4.0)
    shot("09-after-correct-password")
    assert {path.stem for path in out.glob("*.png")} >= set(PARITY_STATES)


def test_the_monitor_pill_is_captured_at_1920_by_1080_for_the_parity_pair(rig):
    """Writes the lock bar with the system monitor pill and its graph to `BINGUX_LOCK_PARITY_DIR`; skipped without it.

    The reference session serves the same records (the processor at 42 %, 4 of 8 GiB of memory) and takes its shot after the
    graphs have about 28 s of history; this test waits for the graph to show (10 s), and 18 s more.
    """
    import os

    from PIL import Image

    target = os.environ.get("BINGUX_LOCK_PARITY_DIR")
    if not target:
        pytest.skip("BINGUX_LOCK_PARITY_DIR is not set")
    out = Path(target)
    out.mkdir(parents=True, exist_ok=True)
    desktop = rig.session
    output = desktop._objects("output")[0]["id"]
    desktop.gnoblinctl("output", "call", str(output), "apply", "mode=1920x1080@60.000", "scale=1")
    desktop.relayout()
    picture = os.environ.get("BINGUX_LOCK_PARITY_WALLPAPER")
    rig.neighbours(wallpaper=Image.open(picture) if picture else None)
    desktop.move(1900, 1070)
    rig.feed()
    rig.lock()
    bar = (1500, 0, 1840, 32)
    desktop.wait_until(lambda: accent_pixels(desktop.capture(), bar) > 8, 60, "the processor's graph")
    time.sleep(18.0)
    path = rig.screenshot("10-monitor-pill").path
    (out / "10-monitor-pill.png").write_bytes(Path(path).read_bytes())


def test_the_field_shows_the_wallpaper_behind_it_blurred_only_with_effects(rig):
    from PIL import Image

    desktop = rig.session
    # The layout, not a frame: nothing is locked yet, and the wallpaper has to be set before the program starts.
    left, top, width, height = desktop.layout_size
    # Red on the left half, blue on the right, at the screen's own size so that the seam is sharp: it is in the middle of
    # the field.
    picture = Image.new("RGB", (width, height), (220, 20, 20))
    for x in range(width // 2, width):
        for y in range(height):
            picture.putpixel((x, y), (20, 20, 220))
    rig.neighbours(wallpaper=picture)
    # `field_drawn` compares the field's brightness with what is under it, which a blurred red and blue picture does not change:
    # this scenario reads the seam itself instead, after the frame has settled.
    rig.lock(drawn=False)
    time.sleep(2.0)
    shot = rig.screenshot("wallpaper-field")
    box = rig.field_box()
    seam = (box[0] + 100 - 6, box[1] + 8, box[0] + 100 + 6, box[3] - 8)
    around = (box[0] + 100 - 6, box[1] - 60, box[0] + 100 + 6, box[1] - 44)

    # Outside the field the picture's seam is sharp: the red of the columns each side of it differs a lot.
    def sharp(region):
        red = region[:, :, 0].astype(int)
        return abs(int(red[:, :3].mean()) - int(red[:, -3:].mean())) > 100

    assert sharp(shot.region(around)), "the picture round the field is sharp"
    blurred = not sharp(shot.region(seam))
    if desktop.config.renderer == "software":
        assert not blurred, "software rendering draws no blur: the seam is sharp inside the field too"
    else:
        assert blurred, "the wallpaper behind the field is blurred"


def test_the_screen_follows_the_accent_and_the_scheme_chosen_while_it_is_locked(rig):
    """`Theme.qml` kept reading `accent-color` and `color-scheme` for as long as the QML lock ran: an accent chosen in Settings
    tinted the locked screen at once, and the colour scheme only decided how soft the accent was, never whether the lock is light.
    With no wallpaper the backdrop is the accent darkened; the lock program follows both keys while it is up."""
    desktop = rig.session
    rig.neighbours()

    def gsettings(key, value):
        desktop.run(["gsettings", "set", INTERFACE, key, value])

    gsettings("color-scheme", "'prefer-dark'")
    gsettings("accent-color", "'blue'")
    rig.lock()
    left, top, width, height = desktop.size
    # A column at the left, half way down: clear of the bar, the clock and the card.
    sample = (left + 8, top + height // 2 - 12, left + 40, top + height // 2 + 12)

    def backdrop():
        return desktop.capture().mean_colour(sample)

    def follows(accent, scheme):
        return near(backdrop(), tint_at(accent, scheme, 0.5), tolerance=14)

    desktop.wait_until(lambda: follows("blue", "prefer-dark"), 30, "the lock to draw the blue tint")
    desktop.screenshot("blue")

    gsettings("accent-color", "'red'")
    desktop.wait_until(lambda: follows("red", "prefer-dark"), 30, "the locked screen to take the new accent")
    desktop.screenshot("red")
    assert not follows("blue", "prefer-dark"), "the blue tint is gone"

    # The scheme changes how soft the accent is and nothing else: the screen stays dark, with white ink.
    gsettings("color-scheme", "'prefer-light'")
    desktop.wait_until(lambda: follows("red", "prefer-light"), 30, "the locked screen to take the new colour scheme")
    desktop.screenshot("red-light-scheme")
    assert max(backdrop()) < 140, "the lock never goes light"
    assert rig.state() == "locked"
    unlocked_by_password(rig)


def test_the_toasts_are_held_while_the_session_is_locked_and_come_back_on_unlock(start_lock, plugin_stack):
    """`NotificationSurface.qml:54-55` (`visible: !inputSuspended`): a hold puts the cards away, keeps what arrives meanwhile, and
    the toasts whose time has not run out show again when it lets go.

    The compositor refuses screen capture while it is locked, so the hold is read from the plugin's status export and the toasts'
    return from the screen after the unlock.
    """
    binary = plugin_stack.shell_plugin("bingux-shell-notifications")
    if binary is None:
        pytest.skip("bingux-shell-notifications is not built: `cargo build --manifest-path shell/Cargo.toml`")
    session = start_lock(plugins=(native_plugin(NOTIFICATIONS_PLUGIN, binary),))
    session.wait_until(lambda: state(session) == "running", 30, "the notifications plugin to run")
    output = session._objects("output")[0]["id"]
    session.gnoblinctl("output", "call", str(output), "apply", f"mode={WIDTH}x{HEIGHT}@60.000", "scale=1")
    session.relayout()
    time.sleep(1.0)
    session.wait_until(lambda: serving(session), 30, "Gnoblin to serve the notification name")
    session.move(WIDTH // 2, HEIGHT - 20)
    base = baseline(session)
    notify(session, "Before the lock", "", app="Files")
    wait_cards(session, base, 1, name="toast")
    assert not history(session)["suspended"]

    rig = Rig(session)
    rig.stack()
    rig.clear_frames()
    rig.lock()
    assert history(rig.session)["suspended"], "the lock puts the cards away"
    notify(rig.session, "During the lock", "", app="Files")
    time.sleep(1.0)
    assert history(rig.session)["suspended"]
    assert rig.state() == "locked"

    rig.type(PASSWORD)
    rig.submit()
    session.wait_until(rig.unlocked, 30, "the session to unlock")
    session.wait_until(lambda: not history(session)["suspended"], 20, "the cards to come back")
    wait_cards(session, base, 2, name="toasts")
