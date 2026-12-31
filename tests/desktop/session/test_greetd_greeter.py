"""The login greeter in a real headless Gnoblin session, driven with the keyboard and the pointer as a person would.

The compositor is started as the greeter session starts it (`gnoblin --config FILE`), with the `greetd-greeter` plugin and the bar and
Control Centre in their `greeter` context. What stands in for the machine:

- greetd: a program in the session (`FAKE_GREETD`) that listens on the socket the plugin's block names, speaks the real protocol
  (a native-endian `u32` length and JSON), accepts one password and logs every request it hears to `/tmp/greetd/requests.jsonl`;
- `bingux-session`: a script that lists four accounts (`luna`, `ada`, `mallory`, `rex`) and two sessions, and records what is
  remembered.

What the tests prove, from the request log and from screenshots of the whole output:

- the card is on the primary output under the bar, and the account's conversation starts when the greeter starts;
- a wrong password is answered by the conversation's refusal and the card keeps its field; the right one makes greetd hear
  `start_session` with the chosen session's command and environment, after the choice was written;
- Switch user, an account row and Escape work with the pointer and the keyboard, and the chosen account's conversation begins;
- the Control Centre opens from the bar and offers the greeter's controls.

No test presses Restart, Shut Down or Suspend: the compositor sends such a verb to the login manager of the machine it runs on. The
sandbox has no system bus (`/run` is empty), so a press would be refused; the tests still do not press.
"""

from __future__ import annotations

import json
import re
import subprocess
from pathlib import Path

import pytest
from bxdesktop import Session
from bxdesktop.kdl import SessionConfig, native_plugin

pytestmark = pytest.mark.needs_gnoblin

PASSWORD = "correct-horse-7f3a"
WRONG = "wrong-guess-91bc"

# Where the card sits: `KioskMetrics::compact` (`crates/ui/src/desktop/kiosk.rs`): 420 wide or the output less 40, 20 padding, a title
# row and a footer row of 36 and a body of 232, 8 between them, centred horizontally and 4 % of the height below the middle.
CARD_WIDTH = 420
PAD = 20
ROW = 36
GAP = 8
BODY = 232
FRAME_HEIGHT = ROW + GAP + BODY + GAP + ROW + 2 * PAD
# The account and session pages show no button in the footer: the row is 0 high, its gap stays, and the card is 36 shorter.
LIST_FRAME_HEIGHT = FRAME_HEIGHT - ROW
# `Page::Accounts` rows: 36 high and 4 apart, from the top of the body.
LIST_ROW = 36
LIST_GAP = 4

FAKE_GREETD = r"""
import json, os, socket, struct, sys

SOCKET = "/tmp/greetd.sock"
LOG = "/tmp/greetd/requests.jsonl"
os.makedirs("/tmp/greetd", exist_ok=True)


def read(connection):
    header = connection.recv(4)
    if len(header) < 4:
        return None
    (length,) = struct.unpack("=I", header)
    data = b""
    while len(data) < length:
        chunk = connection.recv(length - len(data))
        if not chunk:
            return None
        data += chunk
    return json.loads(data)


def send(connection, message):
    data = json.dumps(message).encode()
    connection.sendall(struct.pack("=I", len(data)) + data)


if os.path.exists(SOCKET):
    os.unlink(SOCKET)
server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
server.bind(SOCKET)
server.listen(4)
while True:
    connection, _ = server.accept()
    told = False
    with connection:
        while True:
            request = read(connection)
            if request is None:
                break
            entry = dict(request)
            if request.get("type") == "start_session":
                entry["remembered_first"] = os.path.exists("/tmp/greetd/remembered")
            with open(LOG, "a") as log:
                log.write(json.dumps(entry) + "\n")
            kind = request.get("type")
            if kind == "create_session" and request.get("username") == "rex":
                # An account whose stack tells something first (an error message) and only then asks.
                told = True
                send(connection, {"type": "auth_message", "auth_message_type": "error", "auth_message": "Your password expires soon."})
            elif kind == "create_session":
                send(connection, {"type": "auth_message", "auth_message_type": "secret", "auth_message": "Password: "})
            elif kind == "post_auth_message_response" and told:
                told = False
                send(connection, {"type": "auth_message", "auth_message_type": "secret", "auth_message": "Password: "})
            elif kind == "post_auth_message_response":
                with open("/tmp/greetd/password") as file:
                    right = file.read().strip()
                if request.get("response") == right:
                    send(connection, {"type": "success"})
                else:
                    send(connection, {"type": "error", "error_type": "auth_error", "description": "pam_authenticate failed"})
            else:
                send(connection, {"type": "success"})
"""

# Where `rex` stands in the account list: after `luna`, `ada` and `mallory`.
REX_ROW = 3

# What `bingux-session` answers: four accounts, two sessions, the remembered choice, no biometrics; `remember` is written to a file.
FAKE_SESSION = r"""#!/bin/sh
case "$1" in
    users) echo '{"users":[{"name":"luna","displayName":"Luna Lovegood","icon":"","wallpaper":""},{"name":"ada","displayName":"Ada Lovelace","icon":"","wallpaper":""},{"name":"mallory","displayName":"Mallory Locked","icon":"","wallpaper":""},{"name":"rex","displayName":"Rex Expired","icon":"","wallpaper":""}]}' ;;
    sessions) echo '{"sessions":[{"id":"gnoblin","name":"Gnoblin","command":["/bin/true"],"desktopNames":"Gnoblin"},{"id":"other","name":"Other Desktop","command":["/bin/false"],"desktopNames":"Other"}]}' ;;
    recall) echo '{"user":"luna","session":"gnoblin"}' ;;
    biometrics) echo '{"fingerprint":false,"face":false}' ;;
    remember) shift; echo "$@" >> /tmp/greetd/remembered ;;
esac
"""


@pytest.fixture
def libraries(plugin_stack):
    found = {}
    for key, crate in (
        ("greeter", "bingux-shell-greetd-greeter"),
        ("bar", "bingux-shell-top-bar"),
        ("control_centre", "bingux-shell-control-centre"),
    ):
        library = plugin_stack.shell_plugin(crate)
        if library is None:
            pytest.skip(
                f"{crate} is not built: `cargo build --manifest-path shell/Cargo.toml` and set BINGUX_SHELL_TARGET"
            )
        found[key] = library
    return found


@pytest.fixture
def start(request, plugin_stack, artifact_root, libraries):
    """A function that starts a greeter session; every session it made is stopped afterwards."""
    sessions: list[Session] = []

    def start(name: str = "", motion: bool = False) -> Session:
        config = SessionConfig(
            renderer=request.config.getoption("--renderer"),
            plugins=(
                native_plugin("top-bar", libraries["bar"], context="greeter", metrics=False),
                native_plugin("control-centre", libraries["control_centre"], context="greeter"),
                native_plugin(
                    "greetd-greeter",
                    libraries["greeter"],
                    socket="/tmp/greetd.sock",
                    session_program="/tmp/bin/bingux-session",
                ),
            ),
        )
        label = f"greetd-greeter-{request.node.name}{name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            env={
                **({} if motion else {"BINGUX_REDUCED_MOTION": "1"}),
                "PATH": f"/tmp/bin:{plugin_stack.gnoblin_prefix}/bin:/usr/local/bin:/usr/bin:/bin",
            },
            programs={"bingux-session": FAKE_SESSION, "fake-greetd": "#!/usr/bin/python3\n" + FAKE_GREETD},
            before_compositor=(
                "mkdir -p /tmp/greetd\n"
                f"echo {PASSWORD} > /tmp/greetd/password\n"
                "/tmp/bin/fake-greetd >/logs/greetd.log 2>&1 &\n"
                "for _ in $(seq 1 100); do [ -S /tmp/greetd.sock ] && break; sleep 0.1; done\n"
            ),
        )
        sessions.append(session)
        session.start()
        session.wait_until(
            lambda: plugin_state(session, "greetd-greeter") == "running", 30, "the greeter plugin to run"
        )
        session.wait_until(lambda: drawn(session), 90, "the bar and the card to draw their first frame", interval=0.5)
        return session

    yield start
    for session in sessions:
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


def plugin_state(session: Session, name: str) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == name), {}).get("state")


def heard(session: Session) -> list[dict]:
    """What greetd has heard, in order."""
    log = session.root / "tmp" / "greetd" / "requests.jsonl"
    if not log.exists():
        return []
    return [json.loads(line) for line in log.read_text().splitlines() if line]


def compositor_gone(session: Session) -> bool:
    """Whether the compositor has ended: the sandbox is over or its control socket no longer answers."""
    if not session.alive:
        return True
    try:
        plugin_state(session, "greetd-greeter")
    except Exception:
        return True
    return False


def heard_kinds(session: Session) -> list[str]:
    return [request["type"] for request in heard(session)]


def card_box(session: Session, frame_height: int = FRAME_HEIGHT) -> tuple[int, int, int, int]:
    """The card's rectangle: the output's, and where `KioskMetrics::compact` puts it. `frame_height` is the page's."""
    left, top, width, height = session.size
    card_width = min(CARD_WIDTH, width - 40)
    x = left + round((width - card_width) / 2)
    y = top + round((height - frame_height) / 2 + round(height * 0.04))
    return x, y, x + card_width, y + frame_height


def footer_y(session: Session) -> int:
    _, _, _, bottom = card_box(session)
    return bottom - PAD - ROW // 2


def secondary_spot(session: Session) -> tuple[int, int]:
    """The middle of the left footer button, "Switch user"."""
    left, _, _, _ = card_box(session)
    return left + PAD + 60, footer_y(session)


# The login page of an account with a name, a 72 px avatar, the status line, the 36 px field and, under them, the session link. The
# rows share the 232 px body in proportion to their heights (72, 16, 36, 28 and three gaps of 8) and sit in the middle of their
# shares, so the link's row is 50.9 px lower than packed: its middle is 277 px under the card's top (20 padding, the 36 px title
# row, 8, then 148 + 50.9 to the row and half of its 28).
SESSION_LINK_Y = 277


def session_link_spot(session: Session) -> tuple[int, int]:
    """The middle of the session link, "Gnoblin", under the password field."""
    left, top, right, _ = card_box(session)
    return (left + right) // 2, top + SESSION_LINK_Y


def list_row(session: Session, index: int) -> tuple[int, int]:
    """The middle of row `index` of a list page: under the title row and the gap, centred."""
    left, top, right, _ = card_box(session, LIST_FRAME_HEIGHT)
    return (left + right) // 2, top + PAD + ROW + GAP + LIST_ROW // 2 + index * (LIST_ROW + LIST_GAP)


def wait_heard(session: Session, kind: str, count: int, what: str, timeout: float = 30.0) -> None:
    session.wait_until(lambda: heard_kinds(session).count(kind) >= count, timeout, what)


def bright_pixels(shot, box: tuple[int, int, int, int]) -> int:
    """How many pixels of `box` are near white: the text of the card's title and of the bar's clock, on their dark grounds."""
    return int((shot.region(box).min(axis=2) > 200).sum())


def drawn(session: Session) -> bool:
    """Whether the card and the bar have their first frame: the card's title and the bar's clock are on screen.

    A shell root draws nothing until the font warm-up ends, which takes seconds on a loaded machine, and the screen is black until
    then (the backdrop's gradient may be there before the card is); greetd hearing the first request says nothing about it. A shot
    taken before is no baseline: Return and Escape change it wholesale.
    """
    shot = session.capture()
    left, top, right, _ = card_box(session)
    _, _, width, _ = session.size
    title = (left + PAD, top + PAD, right - PAD, top + PAD + ROW)
    return bright_pixels(shot, title) > 20 and bright_pixels(shot, (0, 0, width, 30)) > 20


def test_the_card_sits_under_the_bar_and_the_remembered_account_is_asked_for_its_password(start):
    session = start()
    wait_heard(session, "create_session", 1, "greetd to hear the remembered account")
    first = heard(session)[0]
    assert first["username"] == "luna", first
    shot = session.settled()
    session.screenshot("card")
    left, top, right, bottom = card_box(session)
    box = (left, top, right, bottom)
    assert not shot.is_blank(box), "the card is drawn"
    assert shot.distinct_colours(box) > 10, "the card holds text and controls, not a flat colour"
    # Outside the card and the bar the backdrop is the tint's own gradient, whatever the renderer.
    corner = (0, session.size[3] // 2, left - 20, session.size[3] // 2 + 100)
    assert shot.distinct_colours(corner) < 40, "the backdrop beside the card is a smooth tint, not content"
    session.log_report().assert_clean()


def test_a_wrong_password_is_refused_and_the_right_one_starts_the_session_after_the_choice_is_written(start):
    session = start()
    wait_heard(session, "create_session", 1, "the conversation to begin")
    session.settled()
    session.type(WRONG)
    session.key("Return", settle=0.5)
    session.wait_until(
        lambda: "cancel_session" in heard_kinds(session), 30, "greetd to hear the cancel after the refusal"
    )
    session.screenshot("refused")
    assert heard_kinds(session) == ["create_session", "post_auth_message_response", "cancel_session"], heard(session)
    assert [r.get("response") for r in heard(session) if r["type"] == "post_auth_message_response"] == [WRONG]
    assert "start_session" not in heard_kinds(session)
    # The refusal leaves the prompt open: the next answer goes to a new conversation, and the right one is accepted. The letters
    # and Return go in without a turn between them.
    session.type(PASSWORD, settle=0)
    session.key("Return", settle=0.5)
    session.wait_until(lambda: "start_session" in heard_kinds(session), 40, "greetd to be asked to start the session")
    assert heard_kinds(session) == [
        "create_session",
        "post_auth_message_response",
        "cancel_session",
        "create_session",
        "post_auth_message_response",
        "start_session",
    ], heard(session)
    answers = [r.get("response") for r in heard(session) if r["type"] == "post_auth_message_response"]
    assert answers == [WRONG, PASSWORD], "the second answer is the right password alone, not added to the first"
    started = next(r for r in heard(session) if r["type"] == "start_session")
    assert started["cmd"] == ["/bin/true"], started
    assert "XDG_CURRENT_DESKTOP=Gnoblin" in started["env"], started
    assert "XDG_SESSION_DESKTOP=gnoblin" in started["env"], started
    assert started["remembered_first"], "the choice was written before the session started"
    remembered = (session.root / "tmp" / "greetd" / "remembered").read_text().split()
    assert remembered == ["luna", "gnoblin"], remembered
    # The greeter's own session ends once greetd took the person's, which is what lets greetd start it.
    session.wait_until(lambda: compositor_gone(session), 30, "the greeter's session to end after start_session")
    assert_no_secret_in_logs(session)


def assert_no_secret_in_logs(session: Session) -> None:
    """Neither password is in the compositor's log or greetd's, read whole; a log that is not there fails the check."""
    compositor = session.log_path("gnoblin.log")
    assert compositor.exists(), f"{compositor} is missing: the check would read nothing"
    assert compositor.read_text(errors="replace").strip(), "gnoblin.log is empty: the check would read nothing"
    assert session.log_path("greetd.log").exists(), "greetd.log is missing"
    for name in ("gnoblin.log", "greetd.log"):
        text = session.log_path(name).read_text(errors="replace")
        assert PASSWORD not in text and WRONG not in text, f"a typed password is in {name}"


def test_the_exit_motion_is_a_pause_before_the_session_starts(start):
    session = start(motion=True)
    wait_heard(session, "create_session", 1, "the conversation to begin")
    session.settled()
    session.type(PASSWORD)
    session.key("Return", settle=0.2)
    session.wait_until(lambda: "start_session" in heard_kinds(session), 40, "greetd to be asked to start the session")
    session.wait_until(lambda: compositor_gone(session), 30, "the greeter's session to end")


def test_escape_on_the_login_page_leaves_the_keyboard_in_the_field(start):
    session = start()
    wait_heard(session, "create_session", 1, "the conversation to begin")
    session.settled()
    session.key("Escape", settle=0.3)
    session.type(PASSWORD, settle=0)
    session.key("Return", settle=0.5)
    session.wait_until(
        lambda: "start_session" in heard_kinds(session), 40, "the password typed after Escape to be accepted"
    )


def test_switch_user_lists_the_accounts_and_choosing_one_begins_its_conversation(start):
    session = start()
    wait_heard(session, "create_session", 1, "the remembered account's conversation")
    login = session.settled()
    box = card_box(session)
    session.click(*secondary_spot(session), settle=0.6)
    accounts = session.settled()
    session.screenshot("accounts")
    assert accounts.changed_fraction(login, box) > 0.05, "Switch user shows the list of accounts"
    session.click(*list_row(session, REX_ROW), settle=0.6)
    wait_heard(session, "create_session", 2, "rex's conversation")
    users = [r["username"] for r in heard(session) if r["type"] == "create_session"]
    assert users[-1] == "rex", users
    back = session.settled()
    session.screenshot("other-account")
    assert back.changed_fraction(accounts, box) > 0.05, "the card returns to the login page"


def test_an_account_whose_stack_tells_before_it_asks_is_answered_in_order(start):
    session = start()
    wait_heard(session, "create_session", 1, "the remembered account's conversation")
    session.click(*secondary_spot(session), settle=0.6)
    session.click(*list_row(session, REX_ROW), settle=0.6)
    wait_heard(session, "create_session", 2, "rex's conversation")
    # The message is answered with no response, then the password question comes.
    session.wait_until(
        lambda: heard_kinds(session)[-2:] == ["create_session", "post_auth_message_response"],
        30,
        "the message to be answered",
    )
    assert "response" not in heard(session)[-1], "an error message is answered with no text"


def test_escape_goes_back_from_the_account_list_and_keeps_the_conversation(start):
    session = start()
    wait_heard(session, "create_session", 1, "the conversation to begin")
    login = session.settled()
    box = card_box(session)
    session.click(*secondary_spot(session), settle=0.6)
    assert session.settled().changed_fraction(login, box) > 0.05
    session.key("Escape", settle=0.6)
    after = session.settled()
    assert after.changed_fraction(login, box, tolerance=12) < 0.02, "Escape returns to the login page as it was"
    assert heard_kinds(session).count("create_session") == 1, "going back starts no new conversation"
    # The field has the keyboard again: typing reaches it.
    session.type("x")
    typed = session.settled()
    assert typed.changed_fraction(after, box) > 0.001


def test_the_control_centre_opens_from_the_bar_with_the_greeters_controls(start):
    session = start()
    wait_heard(session, "create_session", 1, "the conversation to begin")
    session.wait_until(lambda: plugin_state(session, "top-bar") == "running", 30, "the top bar to run")
    session.wait_until(lambda: plugin_state(session, "control-centre") == "running", 30, "the control centre to run")
    before = session.settled()
    _, _, width, _ = session.size
    # The middle of the bar's Control Centre control, 78 px from the output's right edge.
    session.click(width - 78, 16, settle=1.0)
    opened = session.settled()
    session.screenshot("control-centre")
    card = (width - 416 - 12, 40, width - 12, 500)
    assert opened.changed_fraction(before, card) > 0.05, "the Control Centre opened under the bar"
    # Escape closes it: the card region changes again, away from the open Control Centre.
    session.key("Escape", settle=0.8)
    closed = session.settled()
    assert closed.changed_fraction(opened, card, tolerance=12) > 0.05, "Escape closes it"
    session.log_report().assert_clean()


ROOT = Path(__file__).resolve().parents[3]


def packaged_greeter_file(libraries, directory: Path) -> Path:
    """`gnoblin/greeter.kdl` with the packaged plugin paths pointed at the built libraries and the packaged `bingux-session` at the
    stand-in that the session puts in `/tmp/bin` (the packaged path does not exist in the sandbox, so the greeter would find no
    accounts and never open a conversation)."""
    text = (ROOT / "gnoblin" / "greeter.kdl").read_text()
    assert "/usr/local/bin/bingux-session" in text
    text = text.replace("/usr/local/bin/bingux-session", "/tmp/bin/bingux-session")
    for packaged, key in (
        ("libbingux_shell_top_bar.so", "bar"),
        ("libbingux_shell_control_centre.so", "control_centre"),
        ("libbingux_shell_greetd_greeter.so", "greeter"),
    ):
        text = text.replace(f"/usr/lib/bingux/plugins/{packaged}", str(libraries[key]))
    path = directory / "greeter.kdl"
    path.write_text(text)
    return path


def validate(plugin_stack, path: Path) -> subprocess.CompletedProcess:
    return subprocess.run(
        [str(plugin_stack.gnoblin_prefix / "bin" / "gnoblinctl"), "config", "validate", str(path)],
        capture_output=True,
        text=True,
        timeout=60,
        env=plugin_stack.gnoblin_env,
        check=False,
    )


def test_the_packaged_greeter_file_and_the_generated_include_validate(plugin_stack, libraries, tmp_path):
    packaged = packaged_greeter_file(libraries, tmp_path)
    result = validate(plugin_stack, packaged)
    assert result.returncode == 0, result.stdout + result.stderr
    # What `bingux-greeter-session` writes: an include of the packaged file, then a second wallpaper block of its own.
    generated = tmp_path / "generated.kdl"
    generated.write_text(f'include "{packaged}"\nwallpaper {{\n    colour "#202020"\n}}\n')
    result = validate(plugin_stack, generated)
    assert result.returncode == 0, result.stdout + result.stderr
    assert re.search(r"(?m)^greetd-greeter \{", packaged.read_text())


def test_the_greeter_starts_from_the_packaged_file_with_greetd_s_socket_from_the_environment(
    request, plugin_stack, artifact_root, libraries
):
    """The plugin block of the packaged file names no socket: the compositor passes `$GREETD_SOCK` down, and the plugin finds greetd there."""
    directory = artifact_root / "greeter-file"
    directory.mkdir(parents=True, exist_ok=True)
    packaged = packaged_greeter_file(libraries, directory)
    label = f"greetd-greeter-{request.node.name}"
    session = Session(
        plugin_stack,
        artifact_root / label,
        name=label,
        gpu=request.config.getoption("--gpu"),
        desktop="plugins",
        config=SessionConfig(renderer=request.config.getoption("--renderer"), drop_ins=(packaged,)),
        services=(),
        env={
            "BINGUX_REDUCED_MOTION": "1",
            "GREETD_SOCK": "/tmp/greetd.sock",
            "PATH": f"/tmp/bin:{plugin_stack.gnoblin_prefix}/bin:/usr/local/bin:/usr/bin:/bin",
        },
        programs={"bingux-session": FAKE_SESSION, "fake-greetd": "#!/usr/bin/python3\n" + FAKE_GREETD},
        before_compositor=(
            "mkdir -p /tmp/greetd\n"
            f"echo {PASSWORD} > /tmp/greetd/password\n"
            "/tmp/bin/fake-greetd >/logs/greetd.log 2>&1 &\n"
            "for _ in $(seq 1 100); do [ -S /tmp/greetd.sock ] && break; sleep 0.1; done\n"
        ),
    )
    try:
        session.start()
        session.wait_until(
            lambda: plugin_state(session, "greetd-greeter") == "running", 30, "the greeter plugin to run"
        )
        wait_heard(session, "create_session", 1, "greetd to hear a conversation through $GREETD_SOCK")
    finally:
        session.stop()
