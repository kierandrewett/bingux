"""The control-centre plugin in a real Gnoblin session (design/surfaces/control-centre.md).

Each test starts its own headless Gnoblin with only the `control-centre` plugin and the virtual keyboard and pointer. The card is
opened through the plugin's exports (`controls::panel`, `controls::page`), the way `gnoblinctl` reaches it, because the bar that
sends `bingux.panel.request` is another plugin. What is checked is read from screenshots: the card appears at the right of the
output under the bar's height, each page draws, Escape goes back and then closes, and a session action fades the screen to black
and asks `gnoblinctl session` (a fake program in the session's PATH records the request).

Differences from the QML shell that remain (parity shots: `~/.cache/bingux-shell-port/parity/control-centre/INDEX.md`):

* The card fades in over 160 ms and out over 120 ms as the QML's does, but does not also scale from 0.9 about its top middle.
  Gnoblin pivots a node's scale about the node's middle only.
* The card's height follows its content at once; the QML animates it over 180 ms. A popup of the host has no timed size.
* The media card's expanded artwork shows at once; the QML grows it over 280 ms in-out cubic.
* The overview scrolls only through its pages' lists; an overview taller than 0.8 of the output is cut, not scrolled.
* The account button shows the symbolic avatar; the QML shows the account picture when `/var/lib/AccountsService/icons/$USER`
  loads.
* The Tailscale page behind the VPN row (tabs, devices, exit nodes, settings) is not ported.
* Tooltips on the buttons are not shown.
"""

from __future__ import annotations

import stat
import time
from pathlib import Path

import pytest
from bxdesktop import Session
from bxdesktop.imaging import ocr_available
from bxdesktop.kdl import SessionConfig, program_plugin

pytestmark = pytest.mark.needs_gnoblin

CARD_WIDTH = 416
PAGES = ["network", "bluetooth", "audio", "display", "vpn", "power", "customise"]


@pytest.fixture
def control_centre_binary(plugin_stack):
    binary = plugin_stack.shell_binary("bingux-shell-control-centre")
    if binary is None:
        pytest.skip(
            "bingux-shell-control-centre is not built: `cargo build --manifest-path shell/Cargo.toml` and set BINGUX_SHELL_TARGET"
        )
    return binary


@pytest.fixture
def start(request, plugin_stack, artifact_root, control_centre_binary):
    """A function that starts a session with the plugin; every session it made is stopped afterwards."""
    sessions: list[Session] = []

    def start(name: str = "") -> Session:
        config = SessionConfig(
            renderer=request.config.getoption("--renderer"),
            plugins=(program_plugin("control-centre", control_centre_binary),),
        )
        label = f"control-centre-{request.node.name}{name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            env={"BINGUX_REDUCED_MOTION": "1"},
            home_files={},
        )
        sessions.append(session)
        session.start()
        session.wait_until(lambda: plugin_state(session) == "running", 30, "the control-centre plugin to run")
        return session

    yield start
    for session in sessions:
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


def plugin_state(session: Session) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == "control-centre"), {}).get("state")


def call(session: Session, name: str, *args: str) -> str:
    return session.gnoblinctl("plugin", "call", name, *args)


def card_box(session: Session) -> tuple[int, int, int, int]:
    """Where the card is with no control to hang from: 12 px from the right, 40 px down, 416 wide."""
    _, _, width, height = session.size
    return (width - CARD_WIDTH - 12, 40, width - 12, min(height - 112, 40 + 700))


def fake_program(session: Session, name: str, body: str) -> Path:
    """A program in the session's PATH (`/tmp/bin`)."""
    program = session.root / "tmp" / "bin" / name
    program.parent.mkdir(parents=True, exist_ok=True)
    program.write_text(f"#!/bin/sh\n{body}\n")
    program.chmod(program.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    return program


def black(shot) -> bool:
    return int(shot.pixels[..., :3].max()) < 6


def test_the_card_opens_at_the_right_under_the_bar_and_closes(start):
    session = start()
    empty = session.settled()
    box = card_box(session)
    assert call(session, "controls::panel", "open")
    shown = session.settled(box)
    session.screenshot("overview")
    assert shown.changed_fraction(empty, box) > 0.3, "the card is drawn where the QML's is"
    assert shown.is_blank((0, 0, box[0] - 20, 400)), "and nothing else"
    call(session, "controls::panel", "close")
    gone = session.settled(box)
    assert gone.changed_fraction(empty, box, tolerance=12) < 0.02, "the card goes"
    session.log_report().assert_clean()


@pytest.mark.parametrize("page", PAGES)
def test_each_page_draws_and_escape_goes_back_then_closes(start, page):
    session = start(f"-{page}")
    empty = session.settled()
    box = card_box(session)
    call(session, "controls::page", page)
    shown = session.settled(box)
    session.screenshot(f"page-{page}")
    assert shown.changed_fraction(empty, box) > 0.2
    session.key("Escape")
    overview = session.settled(box)
    assert overview.changed_fraction(shown, box) > 0.05, "the first Escape goes back to the overview"
    assert overview.changed_fraction(empty, box) > 0.2
    session.key("Escape")
    gone = session.settled(box)
    assert gone.changed_fraction(empty, box, tolerance=12) < 0.02, "the second closes the card"
    session.log_report().assert_clean()


def test_an_outside_click_closes_the_card(start):
    session = start()
    empty = session.settled()
    box = card_box(session)
    call(session, "controls::panel", "open")
    session.settled(box)
    session.click(200, 600)
    gone = session.settled(box)
    assert gone.changed_fraction(empty, box, tolerance=12) < 0.02


@pytest.mark.skipif(not ocr_available(), reason="tesseract is not installed: the rows are found by their text")
def test_a_session_action_fades_the_screen_to_black_and_asks_for_it(start):
    session = start()
    record = session.root / "tmp" / "session-request"
    fake_program(session, "gnoblinctl", f'echo "$@" > {record.relative_to(session.root)}\nexit 0')
    box = card_box(session)
    # The power button is the second from the right in the header: 32 px wide, 8 px apart.
    call(session, "controls::panel", "open")
    session.settled(box)
    right = box[2] - 16
    session.click(right - 56, box[1] + 32)
    shot = session.settled(box)
    row = shot.find_text("Restart", box)
    assert row is not None, "the power options list shows Restart"
    session.click((row[0] + row[2]) // 2, (row[1] + row[3]) // 2)
    shot = session.settled(box)
    assert shot.find_text("Restart?", box), "the confirmation names the action"
    session.screenshot("confirm")
    action = shot.find_text("Restart", (box[0], box[1] + 140, box[2], box[1] + 260))
    assert action is not None
    session.click((action[0] + action[2]) // 2, (action[1] + action[3]) // 2)
    session.wait_until(lambda: black(session.capture()), 5, "the screen to go black")
    session.wait_until(record.exists, 5, "the request to be made")
    assert record.read_text().split() == ["session", "reboot"]
    session.screenshot("black")
    # The session does not end under the fake request: the screen comes back after the recovery wait.
    session.wait_until(lambda: not black(session.capture()), 20, "the screen to come back")
    time.sleep(0.2)
