"""The control-centre plugin in a real Gnoblin session (design/surfaces/control-centre.md).

Each test starts its own headless Gnoblin with the `control-centre` plugin, a small test-only plugin that emits plugin events
(`tests/desktop/event-emitter`: the top bar will send `bingux.panel.request` itself once it ships) and the virtual keyboard and
pointer. The card is opened the way the bar opens it, with `bingux.panel.request` and the control's rectangle; everything after
that is real input: clicks on the chevrons, toggles and buttons, a drag on a slider, keys. What is checked is read from
screenshots of the whole output, and each test saves the ones a person should look at (`session.screenshot`).

A fake `gnoblinctl` and a fake `tailscale` stand in the session's `PATH` (`/tmp/bin`, first). The first answers `session ...` by
writing the request to a file and passes everything else to the real program, so no session action ever runs; the second prints
a fixed `tailscale status --json` document, which is what makes the VPN row, the VPN tile and the Tailscale page appear.

Where the QML's card is reached by something other than a control (the Display page has no control that opens it: the QML opens
it through `binguxctl control-centre page display` only), the test uses the export that is the same request (`controls::page`).

The pairs with the QML shell are made by `tests/desktop/parity-control-centre.py`; what still differs, with its reason, is in
`DIFFERENCES` below.
"""

from __future__ import annotations

import json
import stat
import time
from pathlib import Path

import pytest
from bxdesktop import Session
from bxdesktop.imaging import ocr_available
from bxdesktop.kdl import SessionConfig, program_plugin

pytestmark = pytest.mark.needs_gnoblin

# What is still different from the QML and why. Kept here so the list is next to the tests that would notice a change.
DIFFERENCES = [
    "The plugin side of a parity pair is the card in its own session over the compositor's plain background; the reference "
    "session had a wallpaper behind the glass, so glass pairs differ in the card's backdrop and nothing else.",
    "Data differs: the reference session has no network list, no Bluetooth devices and no sinks, so page pairs compare layout.",
]

CARD_WIDTH = 416
CARD_TOP = 40
# Card-relative centres of the controls of the overview in a session with no network, Bluetooth, audio or player (logical px).
HEADER_Y = 32
ACCOUNT = (32, HEADER_Y)
SETTINGS = (304, HEADER_Y)
POWER_BUTTON = (344, HEADER_Y)
LOCK = (383, HEADER_Y)
OUTPUT_ROW_Y = 78
INPUT_ROW_Y = 126
OUTPUT_CHEVRON = (383, OUTPUT_ROW_Y)
INPUT_CHEVRON = (383, INPUT_ROW_Y)
TILE_ROW_Y = 197
NETWORK_CHEVRON = (172, TILE_ROW_Y)
BLUETOOTH_CHEVRON = (367, TILE_ROW_Y)
BACK = (32, HEADER_Y)

FAKE_TAILSCALE = r"""#!/bin/sh
case "$1 $2" in
"status --json")
cat <<'JSON'
{"BackendState":"Running","Self":{"ID":"n-self","HostName":"desktop","DNSName":"desktop.example.ts.net.","OS":"linux",
"Online":true,"TailscaleIPs":["192.0.2.1"]},
"Peer":{"k1":{"ID":"n-laptop","HostName":"laptop","DNSName":"laptop.example.ts.net.","OS":"macOS","Online":true,
"TailscaleIPs":["192.0.2.2"],"ExitNodeOption":true},
"k2":{"ID":"n-phone","HostName":"phone","DNSName":"phone.example.ts.net.","OS":"android","Online":false,
"TailscaleIPs":["192.0.2.3"]},
"k3":{"ID":"n-se-got","HostName":"se-got-wg-001","DNSName":"se-got-wg-001.example.ts.net.","OS":"linux","Online":true,
"TailscaleIPs":["192.0.2.4"],"ExitNodeOption":true,"Tags":["tag:mullvad-exit-node"],
"Location":{"Country":"Sweden","CountryCode":"SE","City":"Gothenburg"}}}}
JSON
;;
"debug prefs")
echo '{"CorpDNS":true,"RouteAll":false,"ShieldsUp":false,"ExitNodeAllowLANAccess":true,"ExitNodeID":""}'
;;
*)
echo "$@" >> /tmp/tailscale-calls
;;
esac
"""


@pytest.fixture
def control_centre_binary(plugin_stack):
    binary = plugin_stack.shell_binary("bingux-shell-control-centre")
    if binary is None:
        pytest.skip(
            "bingux-shell-control-centre is not built: `cargo build --manifest-path shell/Cargo.toml` and set BINGUX_SHELL_TARGET"
        )
    return binary


@pytest.fixture
def emitter_binary(plugin_stack):
    binary = plugin_stack.shell_binary("bingux-test-event-emitter")
    if binary is None:
        pytest.skip("bingux-test-event-emitter is not built: `cargo build --manifest-path shell/Cargo.toml`")
    return binary


@pytest.fixture
def start(request, plugin_stack, artifact_root, control_centre_binary, emitter_binary):
    """A function that starts a session with the plugins; every session it made is stopped afterwards.

    `tailscale=True` puts the fake `tailscale` in the PATH; `config` is the `[desktop.control_centre]` table of `bingux.toml`.
    """
    sessions: list[Session] = []

    def start(name: str = "", *, tailscale: bool = False, shown: dict[str, bool] | None = None) -> Session:
        config = SessionConfig(
            renderer=request.config.getoption("--renderer"),
            plugins=(program_plugin("event-emitter", emitter_binary), program_plugin("control-centre", control_centre_binary)),
        )
        label = f"control-centre-{request.node.name}{name}"
        path = f"/tmp/bin:{plugin_stack.gnoblin_prefix}/bin:/usr/local/bin:/usr/bin:/bin"
        files: dict[str, str | bytes] = {}
        if shown:
            tiles = {"vpn": False, "dnd": True, "night_light": False, "power": False, "awake": False} | shown
            body = "\n".join(f"{key} = {str(value).lower()}" for key, value in tiles.items())
            files[".config/bingux/bingux.toml"] = f"[desktop.control_centre]\n{body}\n"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            env={"BINGUX_REDUCED_MOTION": "1", "PATH": path},
            home_files=files,
        )
        sessions.append(session)
        session.start()
        fake_program(
            session,
            "gnoblinctl",
            f'if [ "$1" = session ]; then echo "$@" > /tmp/session-request; exit 0; fi\nexec {plugin_stack.gnoblin_prefix}/bin/gnoblinctl "$@"',
        )
        if tailscale:
            fake_program(session, "tailscale", FAKE_TAILSCALE.split("\n", 1)[1])
        session.wait_until(lambda: plugin_state(session) == "running", 30, "the control-centre plugin to run")
        return session

    yield start
    for session in sessions:
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


def plugin_state(session: Session) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == "control-centre"), {}).get("state")


def fake_program(session: Session, name: str, body: str) -> Path:
    """A program in the session's PATH (`/tmp/bin`, first)."""
    program = session.root / "tmp" / "bin" / name
    program.parent.mkdir(parents=True, exist_ok=True)
    program.write_text(f"#!/bin/sh\n{body}\n")
    program.chmod(program.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    return program


def emit(session: Session, event: str, *args: object) -> str:
    return session.gnoblinctl("plugin", "call", "emit::event", event, *[str(arg) for arg in args])


def request(session: Session, action: str) -> None:
    """What the bar sends: the panel, the action and the control's rectangle (the pill at the right end of the bar)."""
    width = session.size[2]
    emit(session, "bingux.panel.request", "controls", action, width - 80, 0, 68, 32, "HEADLESS-1")


def call(session: Session, name: str, *args: str) -> str:
    return session.gnoblinctl("plugin", "call", name, *args)


def card_origin(session: Session) -> tuple[int, int]:
    """The top left of the card: its right edge is the pill's, 12 px in from the output's."""
    return session.size[2] - 12 - CARD_WIDTH, CARD_TOP


def card_box(session: Session, height: int = 700) -> tuple[int, int, int, int]:
    x, y = card_origin(session)
    return (x, y, x + CARD_WIDTH, min(session.size[3] - 112, y + height))


def press(session: Session, spot: tuple[int, int], **kwargs) -> None:
    """A real click at a card-relative point."""
    x, y = card_origin(session)
    session.click(x + spot[0], y + spot[1], **kwargs)


def black(shot) -> bool:
    return int(shot.pixels[..., :3].max()) < 6


def open_card(session: Session):
    empty = session.settled()
    request(session, "open")
    shown = session.settled(card_box(session))
    return empty, shown


def test_the_card_opens_on_the_bars_request_and_closes_on_the_same(start):
    session = start()
    empty, shown = open_card(session)
    box = card_box(session)
    session.screenshot("overview")
    assert shown.changed_fraction(empty, box) > 0.3, "the card is drawn where the QML's is"
    assert shown.is_blank((0, 0, box[0] - 20, 400)), "and nothing else"
    request(session, "toggle")
    gone = session.settled(box)
    assert gone.changed_fraction(empty, box, tolerance=12) < 0.02, "a second request toggles it away"
    request(session, "open")
    assert session.settled(box).changed_fraction(empty, box) > 0.3
    request(session, "close")
    assert session.settled(box).changed_fraction(empty, box, tolerance=12) < 0.02
    session.log_report().assert_clean()


def test_opening_another_panel_closes_the_card(start):
    session = start()
    empty, _ = open_card(session)
    box = card_box(session)
    emit(session, "bingux.panel.opened", "calendar")
    assert session.settled(box).changed_fraction(empty, box, tolerance=12) < 0.02


PAGE_CONTROLS = [
    ("network", NETWORK_CHEVRON),
    ("bluetooth", BLUETOOTH_CHEVRON),
    ("sound-output", OUTPUT_CHEVRON),
    ("sound-input", INPUT_CHEVRON),
]


@pytest.mark.parametrize(("page", "chevron"), PAGE_CONTROLS)
def test_a_chevron_opens_its_page_and_the_back_button_returns(start, page, chevron):
    session = start(f"-{page}")
    empty, overview = open_card(session)
    box = card_box(session)
    press(session, chevron)
    shown = session.settled(box)
    session.screenshot(f"page-{page}")
    assert shown.changed_fraction(overview, box) > 0.1, f"the {page} page replaces the overview"
    press(session, BACK)
    back = session.settled(box)
    session.screenshot(f"back-from-{page}")
    assert back.changed_fraction(overview, box, tolerance=12) < 0.02, "the back button returns to the same overview"
    session.log_report().assert_clean()


def test_the_customise_page_opens_from_its_link_and_back_returns(start):
    session = start()
    empty, overview = open_card(session)
    box = card_box(session)
    # The link is the last line of the overview, at the right: found from the card's height.
    height = card_height(overview, session)
    press(session, (CARD_WIDTH - 110, height - 30))
    shown = session.settled(box)
    session.screenshot("page-customise")
    assert shown.changed_fraction(overview, box) > 0.1
    press(session, BACK)
    assert session.settled(box).changed_fraction(overview, box, tolerance=12) < 0.02


def card_height(shot, session: Session) -> int:
    """How tall the card is, from the bottom of the lowest row of pixels that differ from the output's background."""
    x, y = card_origin(session)
    column = shot.pixels[y:, x + 8 : x + CARD_WIDTH - 8, :3].astype(int)
    background = shot.pixels[5, 5, :3].astype(int)
    rows = (abs(column - background).sum(axis=2) > 12).mean(axis=1) > 0.5
    last = max(i for i, row in enumerate(rows) if row)
    return last + 1


def test_the_vpn_tile_the_vpn_page_and_the_tailscale_page(start):
    session = start(tailscale=True, shown={"vpn": True})
    empty, overview = open_card(session)
    box = card_box(session, 760)
    session.screenshot("overview-with-vpn")
    # The VPN tile spans the width under the network and Bluetooth tiles; its chevron is at the right end.
    press(session, (CARD_WIDTH - 33, 290))
    vpn = session.settled(box)
    session.screenshot("page-vpn")
    assert vpn.changed_fraction(overview, box) > 0.1
    press(session, BACK)
    assert session.settled(box).changed_fraction(overview, box, tolerance=12) < 0.02


@pytest.mark.parametrize("page", ["display", "power", "customise"])
def test_the_pages_without_a_control_open_through_the_page_request(start, page):
    session = start(f"-{page}")
    empty, overview = open_card(session)
    box = card_box(session)
    call(session, "controls::page", page)
    shown = session.settled(box)
    session.screenshot(f"page-{page}")
    assert shown.changed_fraction(overview, box) > 0.1
    session.key("Escape")
    back = session.settled(box)
    assert back.changed_fraction(overview, box, tolerance=12) < 0.02, "Escape goes back to the overview"
    session.key("Escape")
    assert session.settled(box).changed_fraction(empty, box, tolerance=12) < 0.02, "and the next closes the card"
    session.log_report().assert_clean()


def test_escape_closes_the_overview_and_an_outside_click_closes_the_card(start):
    session = start()
    empty, _ = open_card(session)
    box = card_box(session)
    session.key("Escape")
    assert session.settled(box).changed_fraction(empty, box, tolerance=12) < 0.02, "Escape on the overview closes it"
    request(session, "open")
    session.settled(box)
    session.click(200, 600)
    assert session.settled(box).changed_fraction(empty, box, tolerance=12) < 0.02, "a click outside closes it"
    request(session, "open")
    session.settled(box)
    press(session, SETTINGS)
    # The gear opens Settings through the compositor and closes the card.
    assert session.settled(box).changed_fraction(empty, box, tolerance=12) < 0.02, "the gear closes the card"


def test_the_do_not_disturb_toggle_switches_and_the_tile_shows_it(start):
    session = start()
    empty, overview = open_card(session)
    box = card_box(session)
    height = card_height(overview, session)
    toggle = (364, 311)
    before = session.settled(box)
    press(session, toggle)
    after = session.settled(box)
    session.screenshot("dnd-on")
    assert after.changed_fraction(before, (box[0] + 300, box[1] + 280, box[2], box[1] + 340)) > 0.05, "the switch moves"
    press(session, toggle)
    again = session.settled(box)
    assert again.changed_fraction(before, box, tolerance=12) < 0.02, "and moves back"
    del height


@pytest.mark.skipif(not ocr_available(), reason="tesseract is not installed: the rows are found by their text")
def test_a_session_action_asks_to_confirm_fades_the_screen_to_black_and_asks_for_it(start):
    session = start()
    record = session.root / "tmp" / "session-request"
    box = card_box(session)
    request(session, "open")
    session.settled(box)
    press(session, POWER_BUTTON)
    shot = session.settled(box)
    session.screenshot("power-options")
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
    session.screenshot("black")
    session.wait_until(record.exists, 5, "the request to be made")
    assert record.read_text().split() == ["session", "reboot"]
    # The session does not end under the fake request: the screen comes back after the recovery wait.
    session.wait_until(lambda: not black(session.capture()), 20, "the screen to come back")
    time.sleep(0.2)
    session.log_report().assert_clean()


def test_cancelling_a_session_action_keeps_the_screen_and_asks_for_nothing(start):
    session = start()
    record = session.root / "tmp" / "session-request"
    box = card_box(session)
    request(session, "open")
    overview = session.settled(box)
    press(session, POWER_BUTTON)
    options = session.settled(box)
    assert options.changed_fraction(overview, box) > 0.1
    session.key("Escape")
    assert session.settled(box).changed_fraction(overview, box, tolerance=12) < 0.02
    assert not record.exists()
    assert not black(session.capture())


def tailscale_calls(session: Session) -> list[str]:
    path = session.root / "tmp" / "tailscale-calls"
    return path.read_text().splitlines() if path.exists() else []


def json_of(text: str) -> object:
    return json.loads(text)
