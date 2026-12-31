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

import json
import time

import numpy as np
import pytest
from bxdesktop import Session, backdrop
from bxdesktop.kdl import SessionConfig, native_plugin
from PIL import Image

pytestmark = pytest.mark.needs_gnoblin

PLUGIN = "bingux-notifications"  # not `notifications`: that is the name of Gnoblin's own notification service block
EMITTER = "panel-emitter"
NOTIFICATIONS = "org.freedesktop.Notifications"
OBJECT = "/org/freedesktop/Notifications"
WIDTH, HEIGHT = 1920, 1080
COLUMN = (1480, 0, 1920, 1080)  # where toasts and the history are: the right 440 px of the output
CARD = 384  # the width of a card (hub.rs `CARD`), its right edge 12 px from the output's


@pytest.fixture
def binary(plugin_stack):
    found = plugin_stack.shell_plugin("bingux-shell-notifications")
    if found is None:
        pytest.skip("bingux-shell-notifications is not built: `cargo build --manifest-path shell/Cargo.toml`")
    return found


@pytest.fixture
def emitter(plugin_stack):
    found = plugin_stack.shell_plugin("bingux-test-panel-emitter")
    if found is None:
        pytest.skip("bingux-test-panel-emitter is not built: `cargo build --manifest-path shell/Cargo.toml`")
    return found


@pytest.fixture
def start(request, plugin_stack, artifact_root, binary, emitter):
    """A function that starts a session with the plugin (and the test-only emitter of `bingux.panel.request`)."""
    sessions: list[Session] = []

    def start(
        name: str = "",
        files: dict[str, bytes | str] | None = None,
        reduced_motion: bool = True,
        wallpaper: bool = False,
    ) -> Session:
        """With `wallpaper`, the desktop behind the cards is a bright solid picture, so a card that draws black around itself
        shows (the compositor's own background is black)."""
        config = SessionConfig(
            renderer=request.config.getoption("--renderer"),
            plugins=(
                *((backdrop.plugin(plugin_stack),) if wallpaper else ()),
                native_plugin(PLUGIN, binary),
                native_plugin(EMITTER, emitter),
            ),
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
            env={"BINGUX_REDUCED_MOTION": "1"} if reduced_motion else {},
            home_files={**(backdrop.HOME_FILES if wallpaper else {}), **(files or {})},
        )
        sessions.append(session)
        session.start()
        session.wait_until(lambda: state(session) == "running", 30, "the notifications plugin to run")
        output = session._objects("output")[0]["id"]
        session.gnoblinctl("output", "call", str(output), "apply", f"mode={WIDTH}x{HEIGHT}@60.000", "scale=1")
        session.relayout()
        time.sleep(1.0)
        if wallpaper:
            backdrop.show(session)
        session.wait_until(lambda: serving(session), 30, "Gnoblin to serve the notification name")
        session.move(WIDTH // 2, HEIGHT - 20)  # the pointer well away from every card
        return session

    yield start
    for session in sessions:
        session.stop()


def state(session: Session) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == PLUGIN), {}).get("state")


def serving(session: Session) -> bool:
    done = session.run(
        [
            "gdbus",
            "call",
            "--session",
            "--dest",
            NOTIFICATIONS,
            "--object-path",
            OBJECT,
            "--method",
            f"{NOTIFICATIONS}.GetServerInformation",
        ],
        check=False,
    )
    return done.returncode == 0 and "gnoblin" in done.stdout.lower()


def notify(
    session: Session,
    summary: str,
    body: str = "",
    *,
    app: str = "test",
    icon: str = "",
    actions: tuple[str, ...] = (),
    timeout_ms: int = 0,
    urgency: int = 1,
    replaces: int = 0,
    desktop_entry: str = "",
) -> int:
    """Send one notification over the session bus as an application does; return its id. `timeout_ms` 0 never expires."""
    listing = "[" + ", ".join(f"'{a}'" for a in actions) + "]" if actions else "@as []"
    hints = (
        f"{{'urgency': <byte {urgency}>" + (f", 'desktop-entry': <'{desktop_entry}'>" if desktop_entry else "") + "}"
    )
    reply = session.run(
        ["gdbus", "call", "--session", "--dest", NOTIFICATIONS, "--object-path", OBJECT, "--method", f"{NOTIFICATIONS}.Notify", "--",
         app, str(replaces), icon, summary, body, listing, hints, str(timeout_ms)]
    ).stdout  # fmt: skip
    return int(reply.strip().strip("(),").split()[-1].rstrip(","))


def close_notification(session: Session, identifier: int) -> None:
    session.run(
        [
            "gdbus",
            "call",
            "--session",
            "--dest",
            NOTIFICATIONS,
            "--object-path",
            OBJECT,
            "--method",
            f"{NOTIFICATIONS}.CloseNotification",
            "--",
            str(identifier),
        ]
    )


def call(session: Session, *args: str) -> str:
    return session.gnoblinctl("plugin", "call", *args)


def history(session: Session) -> dict:
    return json.loads(call(session, "notifications::history", "status"))


def wait_count(session: Session, count: int) -> None:
    session.wait_until(lambda: history(session)["count"] == count, 20, f"{count} notifications")


def open_history(session: Session) -> None:
    call(session, "notifications::history", "open")
    session.wait_until(lambda: history(session)["open"], 20, "the history to open")


def close_history(session: Session) -> None:
    call(session, "notifications::history", "close")
    session.wait_until(lambda: not history(session)["open"], 20, "the history to close")


# ---- reading the picture --------------------------------------------------------------------------------------------------


def changed(shot, base, box=COLUMN, tolerance=30) -> np.ndarray:
    """A mask of the pixels of `box` that differ from `base` by more than `tolerance` levels (the shadow of a card is below it)."""
    left, top, right, bottom = box
    a = shot.pixels[top:bottom, left:right].astype(np.int16)
    b = base.pixels[top:bottom, left:right].astype(np.int16)
    return np.abs(a - b).max(axis=2) > tolerance


def cards(shot, base, box=COLUMN, minimum_height=48, tolerance=30) -> list[tuple[int, int, int, int]]:
    """The cards on screen as (left, top, right, bottom) boxes, top to bottom: runs of rows that hold changed pixels."""
    mask = changed(shot, base, box, tolerance)
    rows = mask.sum(axis=1) > 100
    found: list[tuple[int, int, int, int]] = []
    top = None
    for y, on in enumerate([*rows, False]):
        if on and top is None:
            top = y
        elif not on and top is not None:
            if y - top >= minimum_height:
                columns = np.nonzero(mask[top:y].sum(axis=0) > (y - top) // 2)[0]
                if len(columns):
                    found.append(
                        (box[0] + int(columns.min()), box[1] + top, box[0] + int(columns.max()) + 1, box[1] + y)
                    )
            top = None
    return found


def wait_cards(session: Session, base, count: int, timeout: float = 20.0, name: str = "cards"):
    """Wait until `count` cards show and have stopped moving; return (screenshot, boxes)."""
    result = {}

    def ready():
        first = session.capture()
        boxes = cards(first, base)
        if len(boxes) != count:
            return None
        time.sleep(0.5)
        second = session.capture()
        if cards(second, base) != boxes:
            return None
        result["shot"], result["boxes"] = second, boxes
        return True

    try:
        session.wait_until(ready, timeout, f"{count} {name}")
    except TimeoutError:
        session.screenshot(f"no-{count}-{name}")
        raise
    return result["shot"], result["boxes"]


def baseline(session: Session):
    return session.settled(COLUMN)


def buttons_in(shot, card, rows: tuple[int, int]) -> list[tuple[int, int]]:
    """The x extents of the button fills in a card's `rows` (offsets from its top): runs of pixels that are not the card's fill."""
    left, top, right, _ = card
    band = shot.pixels[top + rows[0] : top + rows[1], left + 8 : right - 8].astype(np.int16)
    reference = band[:, 2:3]  # the card's own fill, at its left edge
    differs = (np.abs(band - reference).max(axis=2) > 3).mean(
        axis=0
    ) > 0.5  # a button's fill is 5 levels off the card's
    runs, start = [], None
    for x, on in enumerate([*differs, False]):
        if on and start is None:
            start = x
        elif not on and start is not None:
            if x - start >= 24:
                runs.append((left + 8 + start, left + 8 + x))
            start = None
    return runs


def save(shot, session: Session, name: str) -> None:
    path = session.artefacts / "screenshots"
    path.mkdir(exist_ok=True)
    Image.fromarray(shot.pixels).save(path / f"{name}.png")


# ---- the service ----------------------------------------------------------------------------------------------------------


def test_gnoblin_is_the_notification_server(start):
    session = start()
    assert serving(session)
    session.log_report().assert_clean()


# ---- toasts ---------------------------------------------------------------------------------------------------------------


def test_a_notification_is_a_toast_at_the_top_right(start):
    session = start()
    base = baseline(session)
    notify(session, "Download finished", "report.pdf (2.1 MB) was saved to Downloads", app="Files")
    shot, boxes = wait_cards(session, base, 1, name="toast")
    session.screenshot("toast")
    left, top, right, bottom = boxes[0]
    assert abs(right - (WIDTH - 12)) <= 3, boxes
    assert abs(top - 40) <= 3, boxes
    assert abs((right - left) - CARD) <= 3, boxes
    assert 70 <= bottom - top <= 140, boxes
    assert shot.changed_fraction(base, (0, 0, 1460, HEIGHT)) < 0.001, "nothing is drawn left of the toast's column"
    session.log_report().assert_clean()


def test_a_notification_of_the_shell_itself_shows_its_glyph_in_the_icon_slot(start):
    """The shell's own failures (a missing program, a failed launch) name `dialog-error-symbolic`: a glyph of the bundled set,
    which the card draws in the text colour and not a theme's dark file or a blank slot."""
    session = start()
    base = baseline(session)
    notify(
        session,
        "Could not open Terminal",
        "Install a terminal that provides xdg-terminal-exec.",
        app="Bingux",
        icon="dialog-error-symbolic",
    )
    shot, boxes = wait_cards(session, base, 1, name="toast")
    session.screenshot("shell-toast")
    left, top, _, _ = boxes[0]
    # The icon slot is 32 px square, one padding in from the card's corner; the glyph fills it, so its body is light on the card.
    slot = shot.pixels[top : top + 56, left : left + 56, :3].astype(int)
    light = int((slot.min(axis=2) > 190).sum())
    assert light > 250, f"the 32 px error glyph is light on the card, {light} light pixels in the slot"
    session.log_report().assert_clean()


def test_toasts_stack_with_the_newest_on_top_and_8_px_apart(start):
    session = start()
    base = baseline(session)
    notify(session, "First", "one")
    _, one = wait_cards(session, base, 1, name="toast")
    notify(session, "Second", "two")
    _, two = wait_cards(session, base, 2, name="toasts")
    session.screenshot("two-toasts")
    assert two[0][1] == one[0][1], "the newest takes the first place"
    assert two[1][1] - two[0][3] == 8, two
    notify(session, "Third", "three")
    _, three = wait_cards(session, base, 3, name="toasts")
    session.screenshot("three-toasts")
    assert three[1][1] - three[0][3] == 8 and three[2][1] - three[1][3] == 8, three
    session.log_report().assert_clean()


def action_log(session: Session):
    """Starts a watch on the bus for what the notification server sends; `signals(log)` reads it."""
    return session.spawn(["gdbus", "monitor", "--session", "--dest", NOTIFICATIONS], name="monitor")


def signals(client) -> str:
    return client.log.read_text(errors="replace")


def close_point(card) -> tuple[int, int]:
    """The close button of a card, which shows while the pointer is over it: the right end of the header (16 px padding, a
    32 px header)."""
    left, top, right, _ = card
    return right - 16 - 16, top + 16 + 16


def test_a_toast_with_actions_and_a_critical_one(start):
    session = start()
    base = baseline(session)
    monitor = action_log(session)
    notify(session, "Ada Lovelace", "Lunch at noon?", app="Mail", actions=("reply", "Reply", "archive", "Archive"))
    notify(session, "Meeting in 5 minutes", "Design review, room 4", app="Calendar", urgency=2)
    shot, boxes = wait_cards(session, base, 2, name="toasts")
    session.screenshot("actions-and-critical")
    mail = boxes[1]
    found = buttons_in(shot, mail, (mail[3] - mail[1] - 44, mail[3] - mail[1] - 20))
    assert len(found) == 2, (found, boxes)
    session.click((found[1][0] + found[1][1]) // 2, mail[3] - 28)
    session.wait_until(
        lambda: "ActionInvoked" in signals(monitor) and "archive" in signals(monitor),
        20,
        "the sender to hear 'archive'",
    )
    wait_cards(session, base, 1, name="toast")
    session.log_report().assert_clean()


LONG_ACTION = "Reply to everyone and archive the whole conversation"


def test_a_button_whose_label_is_longer_than_the_card_wraps_it_and_takes_the_columns_width(start):
    session = start()
    base = baseline(session)
    first = notify(session, "Ada Lovelace", "Lunch at noon?", app="Mail", actions=("reply", "Reply"))
    shot, boxes = wait_cards(session, base, 1, name="toast")
    short_card = boxes[0]
    short = buttons_in(shot, short_card, (short_card[3] - short_card[1] - 40, short_card[3] - short_card[1] - 30))
    assert len(short) == 1 and short[0][1] - short[0][0] < 100, "a label that fits makes a button that fits it"
    close_notification(session, first)
    wait_cards(session, base, 0, name="toasts")
    notify(session, "Ada Lovelace", "Lunch at noon?", app="Mail", actions=("reply", LONG_ACTION))
    shot, boxes = wait_cards(session, base, 1, name="toast")
    session.screenshot("long-action-label")
    card = boxes[0]
    tall = card[3] - card[1]
    assert tall - (short_card[3] - short_card[1]) >= 14, "the second line of the label makes the card taller"
    # The button is the column wide (308 px), and 50 px high: 2 lines of 17 px and 16 px of room.
    found = buttons_in(shot, card, (tall - 60, tall - 44))
    assert len(found) == 1 and 304 <= found[0][1] - found[0][0] <= 312, found
    session.log_report().assert_clean()


def test_a_toast_stays_while_the_pointer_is_over_it_and_goes_when_it_leaves(start):
    session = start()
    base = baseline(session)
    notify(session, "Download finished", "report.pdf", app="Files", timeout_ms=4000)
    _, boxes = wait_cards(session, base, 1, name="toast")
    left, top, right, bottom = boxes[0]
    session.move(left + 120, top + 40)
    time.sleep(7.0)  # longer than the 4 s the toast would last
    hovered = session.screenshot("hovered-after-7s")
    assert len(cards(hovered, base)) == 1, "the toast stays while the pointer is on it"
    session.move(WIDTH // 2, HEIGHT - 20)
    wait_cards(session, base, 0, timeout=15, name="toasts")
    assert history(session)["count"] == 1, "it goes to the history"


def test_the_close_button_archives_a_toast(start):
    session = start()
    base = baseline(session)
    notify(session, "Close me", "with the button")
    _, boxes = wait_cards(session, base, 1, name="toast")
    session.move(boxes[0][0] + 100, boxes[0][1] + 40)
    time.sleep(0.5)
    session.screenshot("close-button-shown")
    session.click(*close_point(boxes[0]))
    wait_cards(session, base, 0, name="toasts")
    assert history(session)["count"] == 1


def test_a_swipe_past_48_px_dismisses_a_toast_and_a_shorter_one_snaps_back(start):
    session = start()
    base = baseline(session)
    notify(session, "Swipe me", "to the right")
    _, boxes = wait_cards(session, base, 1, name="toast")
    left, top, right, bottom = boxes[0]
    y = top + 60
    session.drag((left + 60, y), (left + 60 + 24, y))
    _, after = wait_cards(session, base, 1, name="toast")
    assert after == boxes, "24 px is not far enough: the toast is where it was"
    session.drag((left + 60, y), (left + 60 + 160, y))
    wait_cards(session, base, 0, name="toasts")
    assert history(session)["count"] == 1, "a dismissed toast stays in the history"


def vertical_shift(first, second, box, limit=500) -> tuple[int, float]:
    """How far the picture in `box` moved between two screenshots (positive: down), and what is left over, by trying shifts."""
    left, top, right, bottom = box
    a = first.pixels[top:bottom, left:right].astype(np.int16)
    b = second.pixels[top:bottom, left:right].astype(np.int16)
    best = (0, float("inf"))
    for shift in range(-limit, limit + 1):
        if shift >= 0:
            x, y = a[: len(a) - shift], b[shift:]
        else:
            x, y = a[-shift:], b[: len(b) + shift]
        if len(x) < 200:
            continue
        error = float(np.abs(x - y).mean())
        if error < best[1]:
            best = (shift, error)
    return best


def test_the_wheel_scrolls_a_column_of_toasts_taller_than_the_output(start):
    session = start()
    base = baseline(session)
    # Bodies of one to three lines in no repeating order, so that a picture of the column matches itself at one shift only
    # (equal toasts 92 px apart match at every multiple of 92).
    lines = [1, 3, 2, 1, 1, 3, 2, 3, 1, 2, 2, 1, 3, 2]
    for number, count in enumerate(lines):
        notify(session, f"Message {number}", "\n".join(f"line {line} of toast {number}" for line in range(count)))
    wait_count(session, len(lines))
    # The history knows a toast before its window is on screen: wait for the column to fill the output's height.
    session.wait_until(
        lambda: session.capture().changed_fraction(base, COLUMN, tolerance=12) > 0.3,
        60,
        "the column of toasts to be drawn",
    )
    # The pointer goes on a toast (the gaps between toasts are not part of any window).
    left, top, right, bottom = cards(session.settled(COLUMN), base)[1]
    session.move((left + right) // 2, (top + bottom) // 2)
    before = session.settled(COLUMN)
    save(before, session, "column-top")
    session.scroll(1)
    time.sleep(0.5)
    after = session.settled(COLUMN)
    save(after, session, "column-scrolled")
    shift, error = vertical_shift(before, after, (1500, 60, 1920, 1000))
    assert abs(abs(shift) - 160) <= 2 and error < 6, f"a notch moves the column 160 px: {shift} (left over {error})"
    session.scroll(-1)
    time.sleep(0.5)
    back = session.settled(COLUMN)
    assert back.changed_fraction(before, COLUMN, tolerance=12) < 0.02, "and back"


def test_a_click_on_a_card_with_no_default_action_raises_the_applications_window(start):
    session = start()
    base = baseline(session)
    wanted = session.launch(["foot", "--app-id", "bx-wanted", "-T", "wanted", "sleep", "600"], title="wanted")
    other = session.launch(["foot", "--app-id", "bx-other", "-T", "other", "sleep", "600"], title="other")
    session.wait_focused(other)  # the one launched last has the focus
    session.move(WIDTH // 2, HEIGHT - 20)
    base = baseline(session)
    notify(session, "Build finished", "nothing to do here", app="bx-wanted", desktop_entry="bx-wanted")
    _, boxes = wait_cards(session, base, 1, name="toast")
    session.click(boxes[0][0] + 150, boxes[0][1] + 70)
    session.wait_until(
        lambda: next(w for w in session.windows() if w["id"] == wanted.window["id"])["focused"],
        10,
        "the application's window to be raised",
    )
    other.close()
    wanted.close()


def test_a_click_on_a_card_of_an_application_that_is_not_running_starts_it(start):
    entry = (
        "[Desktop Entry]\nType=Application\nName=Bx Launch\nExec=/bin/sh -c 'touch /tmp/bx-launched'\nTerminal=false\n"
    )
    session = start(files={".local/share/applications/bx-launch.desktop": entry})
    base = baseline(session)
    notify(session, "Ready", "start me", app="Bx Launch", desktop_entry="bx-launch")
    _, boxes = wait_cards(session, base, 1, name="toast")
    session.click(boxes[0][0] + 150, boxes[0][1] + 70)
    session.wait_until(
        lambda: session.run(["test", "-e", "/tmp/bx-launched"], check=False).returncode == 0,
        20,
        "the application to start",
    )


@pytest.mark.slow
def test_a_notification_that_arrives_while_the_user_is_away_stays_until_dismissed(start):
    session = start()
    base = baseline(session)
    time.sleep(125)  # two minutes with no input
    notify(session, "While you were away", "stays", timeout_ms=-1)
    _, boxes = wait_cards(session, base, 1, name="toast")
    time.sleep(25)  # longer than the longest a toast lasts
    assert len(cards(session.capture(), base)) == 1, "it stays on screen"
    session.move(boxes[0][0] + 100, boxes[0][1] + 40)
    time.sleep(0.5)
    session.click(*close_point(boxes[0]))
    wait_cards(session, base, 0, name="toasts")


def test_do_not_disturb_keeps_new_notifications_out_of_sight(start):
    session = start()
    base = baseline(session)
    call(session, "notifications::dnd", "on")
    notify(session, "Shh", "quiet")
    wait_count(session, 1)
    time.sleep(1.0)
    assert not cards(session.capture(), base)
    call(session, "notifications::dnd", "off")


def test_a_notification_closed_by_its_sender_goes(start):
    session = start()
    base = baseline(session)
    identifier = notify(session, "Gone soon", "")
    wait_cards(session, base, 1, name="toast")
    close_notification(session, identifier)
    wait_cards(session, base, 0, name="toasts")
    assert history(session)["count"] == 0


def announce(session: Session, what: str) -> None:
    call(session, f"{EMITTER}::announce", "capture", what)


def test_the_toasts_are_hidden_while_the_capture_selector_is_open_and_come_back(start):
    """`NotificationSurface.qml:54-63`: the surface is `visible: !inputSuspended` while `captureTool.opened`."""
    session = start()
    base = baseline(session)
    notify(session, "Before the selector", "", app="Files")
    wait_cards(session, base, 1, name="toast")
    announce(session, "opened")
    session.wait_until(lambda: not cards(session.capture(), base), 20, "the toast to go while the selector is open")
    notify(session, "During the selector", "", app="Files")
    time.sleep(1.0)
    assert not cards(session.capture(), base), "a toast that arrives during the selector is not drawn either"
    announce(session, "closed")
    wait_cards(session, base, 2, name="toasts")
    session.log_report().assert_clean()


# ---- the history ----------------------------------------------------------------------------------------------------------


def request(session: Session, action: str) -> None:
    call(session, f"{EMITTER}::request", "notifications", action)


def test_the_bars_request_event_opens_closes_and_toggles_the_history(start):
    session = start()
    notify(session, "Kept", "in the history")
    wait_count(session, 1)
    request(session, "toggle")
    session.wait_until(lambda: history(session)["open"], 20, "the history to open on the event")
    request(session, "toggle")
    session.wait_until(lambda: not history(session)["open"], 20, "the history to close on the event")
    request(session, "open")
    session.wait_until(lambda: history(session)["open"], 20, "the history to open")
    session.key("Escape")  # at once: the history reports open only when its popup has the keyboard
    session.wait_until(lambda: not history(session)["open"], 20, "Escape to close it")
    request(session, "open")
    session.wait_until(lambda: history(session)["open"], 20, "the history to open")
    request(session, "close")
    session.wait_until(lambda: not history(session)["open"], 20, "the event to close it")


def apps(session: Session) -> list[dict]:
    answer = json.loads(call(session, "bingux.notifications.apps"))
    assert answer["version"] == 1
    return answer["groups"]


def test_the_per_app_export_lists_each_sender_with_its_count_and_newest_cards(start):
    session = start()
    assert apps(session) == []
    notify(session, "Lunch", "1pm?", app="Mail", desktop_entry="org.example.Mail")
    time.sleep(0.05)
    second = notify(session, "Re: lunch", "Sure", app="Mail", desktop_entry="org.example.Mail")
    time.sleep(0.05)
    notify(session, "Hi", "there", app="Chat")
    wait_count(session, 3)
    groups = apps(session)
    assert [(g["desktop_entry"], g["app_name"], g["unread"]) for g in groups] == [
        ("", "Chat", 1),
        ("org.example.Mail", "Mail", 2),
    ]
    assert [card["summary"] for card in groups[1]["latest"]] == ["Re: lunch", "Lunch"]
    assert groups[1]["latest"][0]["body"] == "Sure"
    assert groups[1]["latest"][0]["id"] == second
    assert groups[1]["latest"][0]["time_ms"] > 1_000_000_000_000
    close_notification(session, second)
    session.wait_until(lambda: apps(session)[1]["unread"] == 1, 20, "the closed notification to leave the export")
    assert [card["summary"] for card in apps(session)[1]["latest"]] == ["Lunch"]


def test_an_empty_history_says_so(start):
    session = start()
    base = baseline(session)
    request(session, "open")
    session.wait_until(lambda: history(session)["open"], 20, "the history to open")
    shot = session.settled(COLUMN)
    save(shot, session, "history-empty")
    # `NotificationHistoryPopup.qml` has `surfaceVisible: false`: no card, only the text 48 px down the popup and the "Clear all"
    # button at its right end under it. So the column changes in those two places and nowhere else (the changed share of
    # the whole column is under 1 %, which is why it is not what is measured).
    text, button = (1600, 74, 1830, 102), (1820, 100, 1910, 130)
    assert shot.changed_fraction(base, text, tolerance=30) > 0.02, "the text is drawn"
    assert shot.changed_fraction(base, button, tolerance=12) > 0.3, "the Clear all button is drawn"
    assert shot.changed_fraction(base, COLUMN, tolerance=12) < 0.02, "there is no card behind them"
    session.log_report().assert_clean()


def test_the_history_draws_no_panel_of_its_own_over_the_desktop(start):
    """`NotificationHistoryPopup.qml` has no surface: the empty history is its text and one button, and a full one is its cards,
    each with the desktop showing around it. Over a bright wallpaper a panel behind them would be black."""
    session = start(wallpaper=True)
    wallpaper = session.settled(COLUMN)
    for count in (0, 2):
        for number in range(count):
            notify(session, f"Message {number}", "kept in the history", app=f"App {number}")
        wait_count(session, count)
        time.sleep(0.6)
        if count:
            toasts = session.settled(COLUMN)
            save(toasts, session, "toasts-over-wallpaper")
            black = backdrop.black_pixels(toasts, (COLUMN[0], 34, COLUMN[2], COLUMN[3]))
            assert not black, f"{len(black)} black pixels around the toasts: {black[:6]}"
        request(session, "open")
        session.wait_until(lambda: history(session)["open"], 20, "the history to open")
        shot = session.settled(COLUMN)
        save(shot, session, f"history-over-wallpaper-{count}")
        black = backdrop.black_pixels(shot, (COLUMN[0], 34, COLUMN[2], COLUMN[3]))
        assert not black, f"{len(black)} black pixels in the history with {count} cards: {black[:6]}"
        # Beside the cards (the column's left strip, 60 px clear of the 384 px cards) the desktop is what it was.
        strip = (COLUMN[0], 40, COLUMN[0] + 40, 1000)
        assert shot.changed_fraction(wallpaper, strip, tolerance=4) < 0.01, "the desktop shows beside the history"
        close_history(session)
        time.sleep(0.6)
    session.log_report().assert_clean()


def test_the_history_lists_the_cards_scrolls_and_clears(start):
    session = start()
    base = baseline(session)
    for number in range(12):
        notify(session, f"Message {number}", "kept in the history", app=f"App {number}")
    wait_count(session, 12)
    time.sleep(1.0)
    request(session, "open")
    session.wait_until(lambda: history(session)["open"], 20, "the history to open")
    session.move(1700, 400)
    top = session.settled(COLUMN)
    save(top, session, "history-top")
    session.scroll(1)
    time.sleep(0.6)
    moved = session.settled(COLUMN)
    save(moved, session, "history-scrolled")
    shift, error = vertical_shift(top, moved, (1500, 60, 1920, 700))
    assert shift != 0 and error < 8, (shift, error)
    # "Clear all" is the last thing in the popup: the last run of changed pixels under the cards.
    for _ in range(12):
        session.scroll(1, settle=0.1)
    time.sleep(0.8)
    end = session.settled(COLUMN)
    save(end, session, "history-bottom")
    # "Clear all" is 28 px high at the list's right edge, under the last card. The strip can also hold the last card's bottom
    # edge, so the button is the lowest run of changed rows in it, and its middle is found in those rows only.
    strip = (1700, 840, 1920, 960)
    mask = changed(end, base, strip, 8)
    rows = np.flatnonzero(mask.any(axis=1))
    assert rows.size, "the Clear all button is drawn under the list"
    gaps = np.flatnonzero(np.diff(rows) > 1)
    button_rows = rows[gaps[-1] + 1 :] if gaps.size else rows
    ys, xs = np.nonzero(mask[button_rows[0] : button_rows[-1] + 1])
    assert len(xs) > 500, "the Clear all button is drawn under the list"
    top = strip[1] + int(button_rows[0])
    session.click(strip[0] + int(xs.min() + xs.max()) // 2, top + int(ys.min() + ys.max()) // 2)
    session.wait_until(lambda: history(session)["count"] == 0, 20, "Clear all to remove the cards")
    time.sleep(1.0)
    save(session.capture(), session, "history-cleared")


def test_a_stack_of_one_application_shows_the_next_card_when_its_head_is_dragged(start):
    session = start()
    base = baseline(session)
    for number in range(3):
        notify(session, f"Build {number}", "from the same application", app="Files")
    wait_count(session, 3)
    time.sleep(0.8)
    request(session, "open")
    session.wait_until(lambda: history(session)["open"], 20, "the history to open")
    resting = session.settled(COLUMN)
    save(resting, session, "stack-resting")
    heads = cards(resting, base)
    assert heads, "the stack is drawn"
    left, top, right, bottom = heads[0]
    y = top + 70
    session.move(left + 60, y)
    session.press()
    for step in range(1, 9):
        session.move(left + 60 + step * 5, y, settle=0.05)
    time.sleep(0.6)
    held = session.capture()
    save(held, session, "stack-dragged")
    session.release()
    time.sleep(0.8)
    assert held.changed_fraction(resting, (left, top, right, bottom), tolerance=12) > 0.03, (
        "dragging the head shows what is under it"
    )
    # The pointer rests on the head after the release, which lays the hover layer over it: it leaves before the stack is compared.
    session.move(left + 60, bottom + 400)
    time.sleep(0.5)
    back = session.settled(COLUMN)
    save(back, session, "stack-released")
    assert history(session)["count"] == 3, "a drag that is not far enough dismisses nothing"
    assert back.changed_fraction(resting, COLUMN, tolerance=12) < 0.02, (
        "a drag that is not far enough puts the head back"
    )
