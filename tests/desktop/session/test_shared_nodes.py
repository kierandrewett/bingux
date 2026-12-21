"""Two shell plugins in one session do not share a node (design/shell.md, "Rules").

Every plugin that draws a popup or a card makes the group it sits in (the popup layer, its outside-click catcher, the group of the
free cards) and one node per card. Gnoblin hands a plugin the node it already holds under a name, whoever made it, so a name that
two plugins both use is one node: when the first plugin closes its last card it destroys the group, and the card the second one
still shows goes with it. The second plugin's pane then wrote its picture to a node that was gone on every frame.

This starts the window tools and the notifications plugin together, shows the window tools' first-login card and a toast (both
are free cards, in the group of the output's cards), closes the toast, and checks that the card is still there, drawn, and that
the log says nothing of a picture that could not be written.
"""

from __future__ import annotations

import time

import numpy as np
import pytest
from bxdesktop import Session
from bxdesktop.imaging import Screenshot
from bxdesktop.kdl import Block, SessionConfig, program_plugin

pytestmark = pytest.mark.needs_gnoblin

NOTIFICATIONS = "org.freedesktop.Notifications"
OBJECT = "/org/freedesktop/Notifications"
TOOLS, TOASTS = "window-tools", "bingux-notifications"


@pytest.fixture
def start(request, plugin_stack, artifact_root):
    tools = plugin_stack.shell_binary("bingux-shell-window-tools")
    toasts = plugin_stack.shell_binary("bingux-shell-notifications")
    if tools is None or toasts is None:
        pytest.skip(
            "the window tools and the notifications plugin are not built: `cargo build --manifest-path shell/Cargo.toml`"
        )
    sessions: list[Session] = []

    def start() -> Session:
        config = SessionConfig(
            renderer=request.config.getoption("--renderer"),
            plugins=(
                Block("window-menu", switch=False),
                Block("alerts", switch=False),
                program_plugin(TOOLS, tools),
                program_plugin(TOASTS, toasts),
            ),
            blocks=(Block("notification-toasts", switch=False),),
        )
        label = f"shared-nodes-{request.node.name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            env={"BINGUX_REDUCED_MOTION": "1"},
            # No `bingux.toml`: a new person, who is shown the first-login card.
            home_files={},
        )
        sessions.append(session)
        session.start()
        for name in (TOOLS, TOASTS):
            session.wait_until(lambda name=name: state(session, name) == "running", 30, f"{name} to run")
        session.wait_until(lambda: serving(session), 30, "Gnoblin to serve the notification name")
        return session

    yield start
    for session in sessions:
        session.stop()


def state(session: Session, name: str) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == name), {}).get("state")


def gdbus(session: Session, method: str, *args: str):
    return session.run(
        [
            "gdbus",
            "call",
            "--session",
            "--dest",
            NOTIFICATIONS,
            "--object-path",
            OBJECT,
            "--method",
            f"{NOTIFICATIONS}.{method}",
            *args,
        ],
        check=False,
    )


def serving(session: Session) -> bool:
    done = gdbus(session, "GetServerInformation")
    return done.returncode == 0 and "gnoblin" in done.stdout.lower()


def notify(session: Session, summary: str) -> int:
    reply = gdbus(
        session, "Notify", "--", "test", "0", "", summary, "A toast that stays", "@as []", "{'urgency': <byte 1>}", "0"
    ).stdout
    return int(reply.strip().strip("(),").split()[-1].rstrip(","))


def lines_about_pictures(session: Session) -> int:
    return session.tail("gnoblin.log", 1_000_000).count("a picture could not be written")


def test_a_card_of_one_plugin_outlives_the_cards_of_another(start):
    session = start()
    # A new person is shown the first-login card a second after the start; the desktop is flat black until it comes up.
    time.sleep(3.0)
    with_card = session.settled()
    height, width = with_card.pixels.shape[:2]
    black = Screenshot(path=session.artefacts, pixels=np.zeros((height, width, 3), dtype=np.uint8))
    card = with_card.changed_box(black)
    assert card is not None, "the first-login card is on the screen"
    left, top, right, bottom = card

    # The toast comes up at the top right of the output, above the card in the middle.
    column = (with_card.size[0] - 400, 0, with_card.size[0], 90)
    identifier = notify(session, "Ada Lovelace")
    time.sleep(1.5)
    with_toast = session.settled()
    assert with_toast.changed_fraction(with_card, column) > 0.002, "the toast is on the screen"

    gdbus(session, "CloseNotification", "--", str(identifier))
    time.sleep(2.0)
    after = session.settled()
    session.screenshot("after-the-toast")
    assert after.changed_fraction(with_card, (left, top, right, bottom)) < 0.01, (
        "the card is still drawn after the other plugin closed its last card"
    )
    assert after.changed_fraction(with_card, column) < 0.01, "and the toast is gone"
    assert lines_about_pictures(session) == 0, "no write to a node that is gone"
