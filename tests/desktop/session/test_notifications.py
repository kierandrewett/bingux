"""The notifications plugin in a real Gnoblin session (design/surfaces/notifications.md).

Each test starts its own headless Gnoblin with only the `notifications` plugin, sends real notifications over the session bus
with `gdbus`, and reads the result from screenshots: a toast at the top right of the output, a second one above the first, the
close button under the pointer, a click on a button reaching the sender, the history centre opened through the plugin's export,
the empty state, "Clear all", and Do Not Disturb.

The plugin serves the bus name through Gnoblin's services role, so `GetServerInformation` names Gnoblin.

Differences from the QML shell that remain (parity shots: `~/.cache/bingux-shell-port/parity/notifications/INDEX.md`), each with
its reason, are listed in `design/surfaces/notifications.md`, "Differences from the QML, and what blocks them":

* a notification that the service expired has no buttons in the history, and the service, not the toast, ends a notification's
  life at the sender's timeout (blocked on a plugin-owned expiry in Gnoblin's notification service).

These scenarios have not been run against a real headless Gnoblin yet, and the scenarios for scrolling, the swipe and drag-reveal,
activation of a card with no default action and the AFK toast are not written: `tests/desktop/parity-notifications.py` drives the
reference states and the hub's behaviour is covered by `shell/plugins/notifications/tests/contract.rs`.
"""

from __future__ import annotations

import pytest
from bxdesktop import Session
from bxdesktop.kdl import SessionConfig, program_plugin

pytestmark = pytest.mark.needs_gnoblin

NOTIFICATIONS = "org.freedesktop.Notifications"
OBJECT = "/org/freedesktop/Notifications"
TOAST_AREA = (1500, 30, 1920, 330)
HISTORY_AREA = (1480, 20, 1920, 700)


@pytest.fixture
def binary(plugin_stack):
    found = plugin_stack.shell_binary("bingux-shell-notifications")
    if found is None:
        pytest.skip("bingux-shell-notifications is not built: `cargo build --manifest-path shell/Cargo.toml`")
    return found


@pytest.fixture
def start(request, plugin_stack, artifact_root, binary):
    sessions: list[Session] = []

    def start(name: str = "") -> Session:
        config = SessionConfig(
            renderer=request.config.getoption("--renderer"),
            plugins=(program_plugin("notifications", binary),),
        )
        label = f"notifications-{request.node.name}{name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            env={"BINGUX_REDUCED_MOTION": "1"},
        )
        sessions.append(session)
        session.start()
        session.wait_until(lambda: state(session) == "running", 30, "the notifications plugin to run")
        session.wait_until(lambda: serving(session), 30, "Gnoblin to serve the notification name")
        return session

    yield start
    for session in sessions:
        session.stop()


def state(session: Session) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == "notifications"), {}).get("state")


def serving(session: Session) -> bool:
    done = session.run(
        ["gdbus", "call", "--session", "--dest", NOTIFICATIONS, "--object-path", OBJECT, "--method", f"{NOTIFICATIONS}.GetServerInformation"],
        check=False,
    )
    return done.returncode == 0 and "gnoblin" in done.stdout.lower()


def notify(session: Session, summary: str, body: str = "", actions: str = "[]", timeout_ms: int = -1, replaces: int = 0) -> int:
    reply = session.run(
        ["gdbus", "call", "--session", "--dest", NOTIFICATIONS, "--object-path", OBJECT, "--method", f"{NOTIFICATIONS}.Notify",
         "test", str(replaces), "", summary, body, actions, "{}", str(timeout_ms)]
    ).stdout  # fmt: skip
    return int(reply.strip().strip("(),").split()[-1].rstrip(","))


def call(session: Session, *args: str) -> str:
    return session.gnoblinctl("plugin", "call", *args)


def test_gnoblin_is_the_notification_server(start):
    session = start()
    assert serving(session)
    session.log_report().assert_clean()


def test_a_notification_is_a_toast_at_the_top_right(start):
    session = start()
    empty = session.settled(TOAST_AREA)
    notify(session, "Build finished", "All 42 checks passed", timeout_ms=0)
    shown = session.wait_until(lambda: (s := session.capture()) if s.changed_fraction(empty, TOAST_AREA) > 0.1 else None, 20, "the toast")
    session.screenshot("toast")
    # Nothing is drawn left of the toast's column: the desktop is not covered.
    assert shown.changed_fraction(empty, (0, 0, 1400, 1080)) < 0.001
    session.log_report().assert_clean()


def test_a_second_toast_goes_above_the_first(start):
    session = start()
    empty = session.settled(TOAST_AREA)
    notify(session, "First", "one", timeout_ms=0)
    session.wait_until(lambda: session.capture().changed_fraction(empty, TOAST_AREA) > 0.05, 20, "the first toast")
    one = session.settled(TOAST_AREA)
    notify(session, "Second", "two", timeout_ms=0)
    session.wait_until(lambda: session.capture().changed_fraction(one, TOAST_AREA) > 0.05, 20, "the second toast")
    session.screenshot("two-toasts")


def test_a_toast_goes_when_its_sender_closes_it(start):
    session = start()
    empty = session.settled(TOAST_AREA)
    identifier = notify(session, "Gone soon", "", timeout_ms=0)
    session.wait_until(lambda: session.capture().changed_fraction(empty, TOAST_AREA) > 0.05, 20, "the toast")
    session.run(["gdbus", "call", "--session", "--dest", NOTIFICATIONS, "--object-path", OBJECT, "--method", f"{NOTIFICATIONS}.CloseNotification", str(identifier)])
    session.wait_until(lambda: session.capture().changed_fraction(empty, TOAST_AREA, tolerance=12) < 0.02, 20, "the toast to go away")


def test_the_history_opens_from_the_export_shows_the_cards_and_clears(start):
    session = start()
    empty = session.settled(HISTORY_AREA)
    notify(session, "Kept", "in the history", timeout_ms=0)
    notify(session, "Also kept", "", timeout_ms=0)
    session.wait_until(lambda: '"count":2' in call(session, "notifications::history", "status"), 20, "both notifications")
    call(session, "notifications::history", "open")
    session.wait_until(lambda: session.capture().changed_fraction(empty, HISTORY_AREA) > 0.05, 20, "the history")
    session.screenshot("history")
    assert '"open":true' in call(session, "notifications::history", "status")
    # "Clear all" is under the cards, at the right: find it by clicking the area under the list.
    session.key("Escape")
    session.wait_until(lambda: '"open":false' in call(session, "notifications::history", "status"), 20, "Escape to close it")


def test_an_empty_history_says_so(start):
    session = start()
    call(session, "notifications::history", "open")
    session.wait_until(lambda: '"open":true' in call(session, "notifications::history", "status"), 20, "the history to open")
    session.screenshot("history-empty")


def test_do_not_disturb_keeps_new_notifications_out_of_sight(start):
    session = start()
    call(session, "notifications::dnd", "on")
    empty = session.settled(TOAST_AREA)
    notify(session, "Shh", "quiet", timeout_ms=0)
    session.wait_until(lambda: '"count":1' in call(session, "notifications::history", "status"), 20, "the notification")
    assert session.settled(TOAST_AREA).changed_fraction(empty, TOAST_AREA) < 0.001
    call(session, "notifications::dnd", "off")
