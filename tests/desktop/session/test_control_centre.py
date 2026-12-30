"""The control-centre plugin in a real Gnoblin session (design/surfaces/control-centre.md).

Each test starts its own headless Gnoblin with the `control-centre` plugin, `panel-peer` (a stand-in for the plugin that owns another
panel: it emits `bingux.panel.opened`) and the virtual keyboard and pointer. The card is opened the way `gnoblinctl` opens it
(the `controls::panel` export, the same request as the bar's with no rectangle); the tests of the bar itself start the `top-bar`
plugin too and press its Control Centre control. Everything after that is real input: clicks on the chevrons, toggles and buttons,
a drag on a slider, keys. What is checked is read from screenshots of the whole output, and each test saves the ones a person
should look at (`session.screenshot`).

A fake `tailscale` is in the session's `PATH` (`/tmp/bin`, first). It prints a fixed `tailscale status --json` document, which is what
makes the VPN row, the VPN tile and the Tailscale page appear. A session action is a real call of the compositor's session (`reboot`,
`suspend`...): a headless session has no power backend (only a hardware session reaches the machine's logind), so the compositor
refuses every verb `unavailable` and the card says so. What the plugin asks for
is held by the contract tests (`tests/contract.rs`, `each_session_action_calls_its_method_...`).

Where the QML's card is reached by something other than a control (the Display page has no control that opens it: the QML opens
it through `binguxctl control-centre page display` only), the test uses the export that is the same request (`controls::page`).

The pairs with the QML shell are made by `tests/desktop/parity-control-centre.py`; what still differs, with its reason, is in
`DIFFERENCES` below.
"""

from __future__ import annotations

import json
import os
import re
import stat
import threading
import time
from pathlib import Path

import pytest
from PIL import Image
from bxdesktop import Session
from bxdesktop.imaging import ocr_available
from bxdesktop.kdl import Block, SessionConfig, native_plugin
from bxdesktop.metricsfeed import MetricsFeed

pytestmark = pytest.mark.needs_gnoblin

# What is still different from the QML and why. Kept here so the list is next to the tests that would notice a change.
DIFFERENCES = [
    "The plugin side of a parity pair is the card in its own session over the compositor's plain background; the reference "
    "session had a wallpaper behind the glass, so glass pairs differ in the card's backdrop and nothing else.",
    "Data differs: the reference session had Wi-Fi connected, Bluetooth on, a Speakers output at 100 %, a saved network, a power "
    "profile service and two nearby Bluetooth devices; the plugin session has no NetworkManager, BlueZ, power daemon or "
    "PipeWire (the volume and power-mode tests start their own), so its tiles say Unavailable and its lists are empty. Pages are "
    "compared for layout; rows with data are drawn by the render tests.",
    "Fonts differ: the reference machine has no Adwaita Sans, so Qt drew it in Noto Sans, whose lines are about 1.36 times the size "
    "(the shell's face: 1.21). Wrapped and stacked text is 2 to 4 px taller there, and a row under it sits that much lower, as the "
    'subtitle of a tile and the paragraph of the Display page do. (`BINGUX_PARITY_FONT="Noto Sans"` makes a capture run draw the '
    "plugin in that face; its line pitch does not change, because the desktop text styles have a fixed leading of 1.21 times the "
    "size, so the cards of the Display and VPN pages stay 4 px shorter than the reference's. Whether the QML on a machine that has "
    "Adwaita Sans lays them out the same is not established: that needs the reference taken again on such a machine.)",
]

CARD_WIDTH = 416
CARD_TOP = 40
# The middle of the bar's Control Centre control, from the output's right edge (`test_top_bar.py`: `RIGHT["cluster"]`).
BAR_CLUSTER = 78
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
# The slider's track in the volume rows, card-relative x (read from a screenshot of the overview with audio).
SLIDER_LEFT = 70
SLIDER_RIGHT = 298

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
def control_centre_library(plugin_stack):
    library = plugin_stack.shell_plugin("bingux-shell-control-centre")
    if library is None:
        pytest.skip(
            "bingux-shell-control-centre is not built: `cargo build --manifest-path shell/Cargo.toml` and set BINGUX_SHELL_TARGET"
        )
    return library


@pytest.fixture
def peer_library(plugin_stack):
    library = plugin_stack.shell_plugin("bingux-test-panel-peer")
    if library is None:
        pytest.skip("bingux-test-panel-peer is not built: `cargo build --manifest-path shell/Cargo.toml`")
    return library


@pytest.fixture
def bar_library(plugin_stack):
    library = plugin_stack.shell_plugin("bingux-shell-top-bar")
    if library is None:
        pytest.skip("bingux-shell-top-bar is not built: `cargo build --manifest-path shell/Cargo.toml`")
    return library


@pytest.fixture
def start(request, plugin_stack, artifact_root, control_centre_library, peer_library, bar_library):
    """A function that starts a session with the plugins; every session it made is stopped afterwards.

    `tailscale=True` puts the fake `tailscale` in the PATH; `shown` is the `[desktop.control_centre]` table of `bingux.toml`;
    `bar=True` starts the top bar too, with what the machine would tell it (a metrics feed and a Wi-Fi link).
    """
    sessions: list[Session] = []
    feeds: list[MetricsFeed] = []

    def start(
        name: str = "",
        *,
        tailscale: bool = False,
        shown: dict[str, bool] | None = None,
        audio: bool = False,
        motion: bool = False,
        mode: str | None = None,
        bar: bool = False,
        timing: bool = False,
    ) -> Session:
        config = SessionConfig(
            renderer=request.config.getoption("--renderer"),
            plugins=(
                *((Block("safe-areas", switch=True), native_plugin("top-bar", bar_library)) if bar else ()),
                native_plugin("panel-peer", peer_library),
                native_plugin("control-centre", control_centre_library),
            ),
        )
        label = f"control-centre-{request.node.name}{name}"
        path = f"/tmp/bin:{plugin_stack.gnoblin_prefix}/bin:/usr/local/bin:/usr/bin:/bin"
        files: dict[str, str | bytes] = {}
        settings = ""
        if shown:
            tiles = {"vpn": False, "dnd": True, "night_light": False, "power": False, "awake": False} | shown
            body = "\n".join(f"{key} = {str(value).lower()}" for key, value in tiles.items())
            settings += f"[desktop.control_centre]\n{body}\n"
        # The reference session drew Noto Sans (no Adwaita Sans on that machine): a parity run that wants its line heights
        # names the same family here.
        if font := os.environ.get("BINGUX_PARITY_FONT"):
            settings += f'[appearance]\nfont_family = "{font}"\n'
        if settings:
            files[".config/bingux/bingux.toml"] = settings
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            env=({} if motion else {"BINGUX_REDUCED_MOTION": "1"})
            | ({"BINGUX_SHELL_TIMING": "1"} if timing else {})
            | {"PATH": path},
            home_files=files,
        )
        sessions.append(session)
        session.start()
        if tailscale:
            fake_program(session, "tailscale", FAKE_TAILSCALE.split("\n", 1)[1])
        if audio:
            start_audio(session)
        session.wait_until(lambda: plugin_state(session) == "running", 30, "the control-centre plugin to run")
        session.wait_until(lambda: plugin_state(session, "panel-peer") == "running", 30, "the panel peer to run")
        if bar:
            # What the machine would tell the bar: the status daemon's feed (CPU, memory, keyboard layouts) and a Wi-Fi link.
            feed = MetricsFeed(session.root / "run" / "bingux" / "metrics-v1.sock")
            feed.start()
            feeds.append(feed)
            session.feed = feed
            fake_program(session, "nmcli", "echo wlan0:wifi:connected")
            session.wait_until(lambda: plugin_state(session, "top-bar") == "running", 30, "the top-bar plugin to run")
        if mode:
            output = session._objects("output")[0]["id"]
            session.gnoblinctl("output", "call", str(output), "apply", f"mode={mode}@60.000", "scale=1")
            time.sleep(1.0)
            session.relayout()
        return session

    yield start
    for feed in feeds:
        feed.close()
    for session in sessions:
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


PIPEWIRE_CONFIG = """
context.properties = { core.daemon = true  core.name = pipewire-0  support.dbus = false  mem.allow-mlock = false }
context.spa-libs = { audio.convert.* = audioconvert/libspa-audioconvert  support.* = support/libspa-support }
context.modules = [
    { name = libpipewire-module-protocol-native }
    { name = libpipewire-module-client-node }
    { name = libpipewire-module-access }
    { name = libpipewire-module-adapter }
    { name = libpipewire-module-metadata }
    { name = libpipewire-module-link-factory }
]
context.objects = [
    { factory = metadata args = { metadata.name = default } }
    { factory = adapter args = { factory.name = support.null-audio-sink node.name = test-speaker
        node.description = "Test speaker" media.class = Audio/Sink audio.position = [ FL FR ] object.linger = true node.cache-params = false } }
    { factory = adapter args = { factory.name = support.null-audio-sink node.name = test-microphone
        node.description = "Test microphone" media.class = Audio/Source/Virtual audio.position = [ FL FR ] object.linger = true node.cache-params = false } }
]
"""


def start_audio(session: Session) -> None:
    """A PipeWire daemon in the session with a null speaker and microphone, as the default devices.

    Gnoblin's audio service connects again on its own once the daemon is there; no session manager runs, so the defaults are
    written to the `default` metadata here, as WirePlumber would.
    """
    (session.root / "tmp" / "pipewire.conf").write_text(PIPEWIRE_CONFIG)
    session.spawn(["pipewire", "-c", "/tmp/pipewire.conf"], name="pipewire")
    session.wait_until(
        lambda: 'Found "default" metadata' in pw(session, "pw-metadata", "-n", "default"),
        20,
        "the PipeWire daemon to serve its metadata",
    )
    for key, name in (("default.audio.sink", "test-speaker"), ("default.audio.source", "test-microphone")):
        pw(session, "pw-metadata", "-n", "default", "0", key, json.dumps({"name": name}), "Spa:String:JSON")


def pw(session: Session, program: str, *args: str) -> str:
    done = session.run([program, *args], check=False, timeout=10)
    return done.stdout + done.stderr


def pw_props(session: Session, name: str) -> tuple[float, bool]:
    """The first channel volume (linear) and the mute of the node `name`."""
    for node in json.loads(session.run(["pw-dump"], timeout=10).stdout):
        if node.get("info", {}).get("props", {}).get("node.name") == name:
            for param in reversed(node["info"]["params"].get("Props", [])):
                if "channelVolumes" in param:
                    return param["channelVolumes"][0], bool(param.get("mute"))
    raise AssertionError(f"PipeWire has no node {name}")


def plugin_state(session: Session, name: str = "control-centre") -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == name), {}).get("state")


def fake_program(session: Session, name: str, body: str) -> Path:
    """A program in the session's PATH (`/tmp/bin`, first)."""
    program = session.root / "tmp" / "bin" / name
    program.parent.mkdir(parents=True, exist_ok=True)
    program.write_text(f"#!/bin/sh\n{body}\n")
    program.chmod(program.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    return program


def request(session: Session, action: str) -> None:
    """What the bar's control sends, with no rectangle: the card then sits at the right under the bar."""
    call(session, "controls::panel", action)


def call(session: Session, name: str, *args: str) -> str:
    return session.gnoblinctl("plugin", "call", name, *args)


def card_origin(session: Session) -> tuple[int, int]:
    """The top left of the card: its right edge is the pill's, 12 px in from the output's."""
    return getattr(session, "card_right", session.size[2] - 12) - CARD_WIDTH, CARD_TOP


def card_box(session: Session, height: int = 700) -> tuple[int, int, int, int]:
    x, y = card_origin(session)
    return (x, y, x + CARD_WIDTH, min(session.size[3] - 112, y + height))


def press(session: Session, spot: tuple[int, int], **kwargs) -> None:
    """A real click at a card-relative point."""
    x, y = card_origin(session)
    session.click(x + spot[0], y + spot[1], **kwargs)


def black(shot) -> bool:
    return int(shot.pixels[..., :3].max()) < 6


def later(session: Session, box, before, timeout: float = 10.0):
    """The settled screen after something that must change `box`: waits for the change first (the box can be slow to draw), then for quiet."""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if session.capture().changed_fraction(before, box, tolerance=2) > 0.002:
            break
        time.sleep(0.1)
    return session.settled(box)


def open_card(session: Session):
    empty = session.settled()
    request(session, "open")
    shown = later(session, card_box(session), empty)
    return empty, shown


def test_the_card_opens_on_the_bars_request_and_closes_on_the_same(start):
    session = start()
    empty, shown = open_card(session)
    box = card_box(session)
    session.screenshot("overview")
    assert shown.changed_fraction(empty, box) > 0.3, "the card is drawn where the QML's is"
    assert shown.is_blank((0, 0, box[0] - 20, 400)), "and nothing else"
    request(session, "toggle")
    gone = later(session, box, shown)
    assert gone.changed_fraction(empty, box, tolerance=12) < 0.02, "a second request toggles it away"
    request(session, "open")
    assert later(session, box, gone).changed_fraction(empty, box) > 0.3
    request(session, "close")
    assert later(session, box, shown).changed_fraction(empty, box, tolerance=12) < 0.02
    session.log_report().assert_clean()


def test_the_card_is_opaque_when_the_renderer_cannot_blur_and_translucent_when_it_can(start):
    """The software renderer draws the flat palette (`Theme.softwareRendering`): the card's fill is the opaque #2c2c2c, whatever is behind it."""
    session = start()
    _, shown = open_card(session)
    x, y = card_origin(session)
    fill = tuple(int(value) for value in shown.pixels[y + 300, x + 8, :3])
    if session.config.renderer == "software":
        assert fill == (44, 44, 44), f"the flat card's fill is #2c2c2c, got {fill}"
    else:
        assert fill != (44, 44, 44), f"the glass card shows what is behind it, got {fill}"
    session.log_report().assert_clean()


def test_opening_another_panel_closes_the_card(start):
    session = start()
    empty, shown = open_card(session)
    box = card_box(session)
    call(session, "peer::opened", "calendar")
    assert later(session, box, shown).changed_fraction(empty, box, tolerance=12) < 0.02


def test_the_bars_control_opens_the_card_under_it_and_a_second_press_closes_it(start):
    """The real top bar: its Control Centre control sends the panel request with its own rectangle."""
    session = start(bar=True, mode="1920x1080")
    # The control's right edge is 49 px in from the output's (the reference geometry of the bar).
    session.card_right = 1871
    box = card_box(session)
    control = (session.size[2] - BAR_CLUSTER, 16)
    time.sleep(2.0)
    empty = session.settled(box)
    session.click(*control)
    shown = later(session, box, empty)
    session.screenshot("from-the-bar")
    assert shown.changed_fraction(empty, box) > 0.3, "the card is drawn under the control"
    session.click(*control)
    # The pointer resting on the control would raise the bar's own tooltip under it, inside the card's box.
    session.move(session.size[2] // 2, session.size[3] // 2)
    gone = later(session, box, shown)
    assert gone.changed_fraction(empty, box, tolerance=12) < 0.02, "a second press of the control takes it away"
    session.log_report().assert_clean()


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
    shown = later(session, box, overview)
    session.screenshot(f"page-{page}")
    assert shown.changed_fraction(overview, box) > 0.1, f"the {page} page replaces the overview"
    press(session, BACK)
    back = later(session, box, shown)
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
    shown = later(session, box, overview)
    session.screenshot("page-customise")
    assert shown.changed_fraction(overview, box) > 0.1
    press(session, BACK)
    assert later(session, box, shown).changed_fraction(overview, box, tolerance=12) < 0.02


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
    press(session, (372, 308))
    vpn = later(session, box, overview)
    session.screenshot("page-vpn")
    assert vpn.changed_fraction(overview, box) > 0.1
    press(session, BACK)
    assert later(session, box, vpn).changed_fraction(overview, box, tolerance=12) < 0.02


@pytest.mark.parametrize("page", ["display", "power", "customise"])
def test_the_pages_without_a_control_open_through_the_page_request(start, page):
    session = start(f"-{page}")
    empty, overview = open_card(session)
    box = card_box(session)
    call(session, "controls::page", page)
    shown = later(session, box, overview)
    session.screenshot(f"page-{page}")
    assert shown.changed_fraction(overview, box) > 0.1
    session.key("Escape")
    back = later(session, box, shown)
    assert back.changed_fraction(overview, box, tolerance=12) < 0.02, "Escape goes back to the overview"
    session.key("Escape")
    assert later(session, box, back).changed_fraction(empty, box, tolerance=12) < 0.02, "and the next closes the card"
    session.log_report().assert_clean()


def test_escape_closes_the_overview_and_an_outside_click_closes_the_card(start):
    session = start()
    empty, shown = open_card(session)
    box = card_box(session)
    session.key("Escape")
    gone = later(session, box, shown)
    assert gone.changed_fraction(empty, box, tolerance=12) < 0.02, "Escape on the overview closes it"
    request(session, "open")
    shown = later(session, box, gone)
    session.click(200, 600)
    gone = later(session, box, shown)
    assert gone.changed_fraction(empty, box, tolerance=12) < 0.02, "a click outside closes it"
    request(session, "open")
    shown = later(session, box, gone)
    press(session, SETTINGS)
    # The gear opens Settings through the compositor and closes the card.
    assert later(session, box, shown).changed_fraction(empty, box, tolerance=12) < 0.02, "the gear closes the card"


def test_the_do_not_disturb_toggle_switches_and_the_tile_shows_it(start):
    session = start()
    empty, overview = open_card(session)
    box = card_box(session)
    height = card_height(overview, session)
    toggle = (364, 311)
    before = session.settled(box)
    press(session, toggle)
    after = later(session, box, before)
    session.screenshot("dnd-on")
    assert after.changed_fraction(before, (box[0] + 300, box[1] + 280, box[2], box[1] + 340)) > 0.05, "the switch moves"
    press(session, toggle)
    again = later(session, box, after)
    assert again.changed_fraction(before, box, tolerance=12) < 0.02, "and moves back"
    del height


# Card-relative centres of the rows of the power options page and of its confirmation step.
RESTART_ROW = (200, 168)
CONFIRM_ROW = (200, 138)


def confirm_restart(session: Session):
    """Opens the card, the power options and the Restart confirmation, and presses its Restart row; returns the card box and the confirmation screen."""
    box = card_box(session)
    empty = session.settled()
    request(session, "open")
    overview = later(session, box, empty)
    press(session, POWER_BUTTON)
    options = later(session, box, overview)
    session.screenshot("power-options")
    press(session, RESTART_ROW)
    confirm = later(session, box, options)
    session.screenshot("confirm")
    assert confirm.changed_fraction(options, box) > 0.05, "the confirmation replaces the list"
    press(session, CONFIRM_ROW)
    return box, confirm


def test_a_session_action_asks_to_confirm_asks_the_compositor_and_says_when_it_is_refused(start):
    """Restart is confirmed; the plugin then asks the compositor's session for `reboot`. A headless session has no power backend
    (Gnoblin gives the machine's logind to a hardware session only, so a test never reaches the host's), so the compositor refuses
    the verb `unavailable` and the confirmation says the request could not be completed.

    The compositor logs nothing for that refusal, and the screen is black only from the end of the fade until it arrives, which is
    at once: the black frame is over before a screenshot can see it. That the screen goes black, and only then asks, is the
    contract tests' (`tests/contract.rs`, `each_session_action_calls_its_method_of_the_compositors_session_once_the_screen_is_black`).
    This test proves the refusal comes back to the card: a request nobody answers leaves the screen black until the plugin gives up
    after ten seconds, so a screen that is back well before then, showing the failure, was refused."""
    session = start()
    box, confirm = confirm_restart(session)
    pressed = time.monotonic()
    # The fade out and the request take 350 ms and the fade back 180 ms: after a second the screen is back unless the verb was not
    # answered, which leaves it black until the plugin's ten second deadline, past this wait.
    session.wait_until(
        lambda: (
            time.monotonic() - pressed > 1.0
            and not black(shot := session.capture())
            and shot.changed_fraction(confirm, box, tolerance=2) > 0.002
        ),
        8,
        "the screen to be back with the compositor's refusal",
    )
    back = time.monotonic() - pressed
    assert back < 9.0, f"the screen came back after {back:.1f} s: the plugin gave up, the compositor did not answer"
    refused = session.settled(box)
    session.screenshot("refused")
    assert not black(refused), "the screen stays back"
    assert refused.changed_fraction(confirm, box) > 0.01, "the confirmation says the request could not be completed"
    if ocr_available():
        # The shell's own words, read from the screen: the user is told, not left with a card that merely looks different.
        assert confirm.find_text("could not complete", box) is None, "the question does not say it yet"
        assert refused.find_text("could not complete", box) is not None, (
            "the card says the request could not be completed"
        )
    time.sleep(0.2)
    session.log_report().assert_clean()


def test_cancelling_a_session_action_keeps_the_screen_and_asks_for_nothing(start):
    session = start()
    box = card_box(session)
    empty = session.settled()
    request(session, "open")
    overview = later(session, box, empty)
    press(session, POWER_BUTTON)
    options = later(session, box, overview)
    assert options.changed_fraction(overview, box) > 0.1
    session.key("Escape")
    assert later(session, box, options).changed_fraction(overview, box, tolerance=12) < 0.02
    assert not black(session.capture())


def drag(session: Session, start: tuple[int, int], end: tuple[int, int], steps: int = 8) -> None:
    """A real drag: press at `start`, move along a line to `end` in small steps, release."""
    session.move(*start)
    session._pointer.send("press left")
    time.sleep(0.1)
    for step in range(1, steps + 1):
        session.move(
            start[0] + (end[0] - start[0]) * step // steps, start[1] + (end[1] - start[1]) * step // steps, settle=0.05
        )
    session._pointer.send("release left")
    time.sleep(0.3)


def audio_rows_ready(session: Session) -> bool:
    """Whether both volume rows show the level of their device: the thumbs sit where 100 % is (two thirds along the output's track,
    at the end of the microphone's), where a row that has no level yet, because Gnoblin's audio service has not read the sound
    server, has its thumb at the left end, dimmed, with a dash for a readout and no reaction to a press."""
    shot = session.capture()
    x, y = card_origin(session)
    thumbs = (
        (x + SLIDER_LEFT + (SLIDER_RIGHT - SLIDER_LEFT) * 2 // 3, y + OUTPUT_ROW_Y),
        (x + SLIDER_RIGHT, y + INPUT_ROW_Y),
    )
    return all(int(shot.pixels[ty, tx, :3].min()) > 200 for tx, ty in thumbs)


def test_the_volume_slider_drags_and_the_mute_button_toggles(start):
    session = start(audio=True)
    box = card_box(session)
    empty = session.settled()
    request(session, "open")
    later(session, box, empty)
    # The service reconnects to the sound server every two seconds until it is there, so on a busy machine the card can be up with
    # its rows still waiting: a press on a row that waits does nothing, as in the QML.
    session.wait_until(lambda: audio_rows_ready(session), 30, "both volume rows to show the level of their device")
    session.settled(box)
    x, y = card_origin(session)
    left, right = x + SLIDER_LEFT, x + SLIDER_RIGHT
    row = y + OUTPUT_ROW_Y
    drag(session, (left + 1, row), (left + (right - left) // 2, row))
    session.settled(box)
    session.screenshot("volume-half")
    session.wait_until(lambda: pw_props(session, "test-speaker")[0] < 0.9, 5, "the volume to follow the drag")
    half, _ = pw_props(session, "test-speaker")
    assert 0.05 < half < 0.9, f"a drag to the middle of the slider sets a middle volume, got {half}"
    drag(session, (left + 20, row), (right + 40, row))
    session.settled(box)
    session.screenshot("volume-max")
    session.wait_until(lambda: pw_props(session, "test-speaker")[0] > half, 5, "the volume to rise")
    top, _ = pw_props(session, "test-speaker")
    assert top > half, "a drag past the right end raises it to the top of the range"
    drag(session, (right, row), (left - 40, row))
    session.settled(box)
    session.wait_until(lambda: pw_props(session, "test-speaker")[0] < 0.01, 5, "the volume to reach zero")
    zero, _ = pw_props(session, "test-speaker")
    assert zero < 0.01, f"a drag past the left end mutes the level, got {zero}"
    press(session, (32, OUTPUT_ROW_Y))
    session.wait_until(lambda: pw_props(session, "test-speaker")[1], 5, "the speaker to be muted")
    session.screenshot("muted")
    press(session, (32, OUTPUT_ROW_Y))
    session.wait_until(lambda: not pw_props(session, "test-speaker")[1], 5, "the speaker to be unmuted")
    drag(session, (left + 1, y + INPUT_ROW_Y), (right, y + INPUT_ROW_Y))
    session.settled(box)
    session.screenshot("input-volume")
    session.wait_until(lambda: pw_props(session, "test-microphone")[0] > 0.9, 5, "the microphone to reach full")
    microphone, _ = pw_props(session, "test-microphone")
    assert microphone > 0.9, f"a drag to the right end sets the microphone to full, got {microphone}"
    session.log_report().assert_clean()


def card_extent(shot, session: Session) -> tuple[int, int]:
    """The card's top and bottom rows (absolute), from the rows of the card's column that differ from the background."""
    x, y = card_origin(session)
    column = shot.pixels[:, x + 40 : x + CARD_WIDTH - 40, :3].astype(int)
    background = shot.pixels[5, 5, :3].astype(int)
    rows = [i for i, row in enumerate((abs(column - background).sum(axis=2) > 12).mean(axis=1) > 0.5) if row and i > 20]
    return (rows[0], rows[-1]) if rows else (0, 0)


SAMPLERS = 8


def frames_around(session: Session, action, seconds: float) -> list:
    """Screenshots taken by `SAMPLERS` threads, from before `action` runs until `seconds` after it returned, in the order they came back.

    A screenshot is of the screen at one moment inside a `grim` run, and a run takes 100 ms or more (a few hundred on a loaded
    machine, and a click or a `gnoblinctl` call takes as long again), so a thread that starts after the action has returned misses
    a 160 ms motion, and one thread that was already capturing sees it once or twice, or not at all. Threads that start apart
    read the screen at moments that are spread out, so together they see a motion in most openings; a test that needs one frame of
    it opens the card again, up to `ATTEMPTS` times.
    """
    shots: list = []
    done = threading.Event()
    lock = threading.Lock()

    def grab(number: int) -> None:
        time.sleep(0.02 * number)
        while not done.is_set():
            shot = session.capture(f"grim-sampler-{number}", level=1)
            with lock:
                shots.append(shot)

    threads = [threading.Thread(target=grab, args=(number,)) for number in range(SAMPLERS)]
    for thread in threads:
        thread.start()
    try:
        action()
        time.sleep(seconds)
    finally:
        done.set()
        for thread in threads:
            thread.join()
    return shots


ATTEMPTS = 8


@pytest.fixture
def glass(request) -> None:
    """Skips a test on the software renderer, the flat look, whose transitions are immediate (the QML under `BINGUX_SOFTWARE_RENDERING=1`)."""
    if request.config.getoption("--renderer") == "software":
        pytest.skip(
            "the flat look (the software renderer) has no transitions; the glass look is tested on --renderer gles"
        )


@pytest.fixture
def flat(request) -> None:
    """Skips a test on a renderer that blurs, where the card animates."""
    if request.config.getoption("--renderer") != "software":
        pytest.skip("the glass look animates; the flat look (the software renderer) is tested on --renderer software")


def opening_extents(session: Session, box, closed) -> list[tuple[int, int]]:
    """The card's extent in each frame of one opening, after it was closed and the screen was `closed`."""
    shots = frames_around(session, lambda: request(session, "open"), 1.0)
    later(session, box, closed)
    return [card_extent(shot, session) for shot in shots]


# How far, in px, a frame's top edge may be from where the card ends: a scaled edge is rounded to a row, and the row is read
# against a colour threshold.
TOP_EDGE_SLACK = 3

# How many part-grown frames the test collects, over as many openings as it takes (at most `ATTEMPTS`).
PART_GROWN_FRAMES = 4


def test_the_card_opens_by_growing_about_its_top_edge(start, glass):
    """The open motion (scale 0.9 to 1 about the top edge, 160 ms) seen in screenshots taken by several threads at once.

    The motion starts when the card's first picture reaches the compositor, so a card that takes a while to draw still plays all
    of it. The frames of one opening are read at spread-out moments: some show the card before it is there, some whole, and, if
    the motion is played where it can be seen, some part-grown. The card grows by one scale track on the card, whose pivot is the middle
    of its top edge (`PopupSpec::zoom_from`), so in every frame the top edge is where the card ends: no part-grown frame has it
    anywhere else, however busy the compositor is.
    """
    session = start(motion=True)
    box = card_box(session)
    empty = session.settled()
    request(session, "open")
    final = later(session, box, empty)
    session.screenshot("opened")
    top, bottom = card_extent(final, session)
    assert bottom - top > 300
    grown: list[tuple[int, int]] = []
    extents: list[tuple[int, int]] = []
    for _ in range(ATTEMPTS):
        request(session, "close")
        gone = later(session, box, final)
        extents = opening_extents(session, box, gone)
        grown += [(t, b) for t, b in extents if b > t and (b - t) < (bottom - top) - 6]
        if len(grown) >= PART_GROWN_FRAMES:
            break
    assert grown, (
        f"no frame in {ATTEMPTS} openings shows the card part-grown (the last opening's frames: {extents}; the card ends at {(top, bottom)})"
    )
    off = [(t, b) for t, b in grown if abs(t - top) > TOP_EDGE_SLACK]
    assert not off, (
        f"part-grown frames have their top edge off {top} by more than {TOP_EDGE_SLACK} px: {off} of {grown}"
    )
    for t, b in grown:
        assert b < bottom, f"a part-grown frame ends above where the card ends ({bottom}): {grown}"


def test_the_flat_card_opens_at_once(start, flat):
    """`Theme.reducedMotion` is on for the software renderer (Theme.qml:233): every frame shows the card gone or whole."""
    session = start(motion=True)
    box = card_box(session)
    empty = session.settled()
    request(session, "open")
    final = later(session, box, empty)
    assert final.changed_fraction(empty, box) > 0.3, "the card is drawn"
    request(session, "close")
    gone = later(session, box, final)
    shots = frames_around(session, lambda: request(session, "open"), 1.0)
    later(session, box, gone)
    kinds = [
        "gone"
        if shot.changed_fraction(empty, box, tolerance=12) < 0.01
        else "whole"
        if shot.changed_fraction(final, box, tolerance=12) < 0.01
        else "between"
        for shot in shots
    ]
    assert "whole" in kinds, f"the card was whole in none of the frames: {kinds}"
    assert "between" not in kinds, f"a frame shows the card neither gone nor whole: {kinds}"
    session.log_report().assert_clean()


def test_the_card_follows_a_page_s_height_by_animating_it(start, glass):
    """The card's height follows its content over 180 ms (`ControlCentre.qml:143-148`): a frame between the two heights."""
    session = start(motion=True)
    box = card_box(session)
    empty = session.settled()
    request(session, "open")
    overview = later(session, box, empty)
    _, bottom = card_extent(overview, session)
    heights: list[int] = []
    page_bottom = bottom
    for attempt in range(ATTEMPTS):
        shots = frames_around(session, lambda: press(session, NETWORK_CHEVRON, settle=0.0), 1.0)
        page = later(session, box, overview)
        _, page_bottom = card_extent(page, session)
        assert page_bottom < bottom - 20, "the Network page is shorter than the overview"
        heights = [card_extent(shot, session)[1] for shot in shots]
        if any(page_bottom + 4 < h < bottom - 4 for h in heights):
            break
        press(session, BACK, settle=0.0)
        overview = later(session, box, page)
    else:
        raise AssertionError(
            f"no frame in {ATTEMPTS} page changes is between the two heights ({page_bottom}, {bottom}); last {heights}"
        )
    assert min(heights) >= page_bottom - 4, f"it never goes below the page's height {page_bottom}: {heights}"


def accent_pixels(shot, session: Session, spot: tuple[int, int], half: int = 18) -> int:
    """How many pixels of the square round the card-relative `spot` are the accent: a control's focus ring is made of them."""
    x, y = card_origin(session)
    square = shot.pixels[y + spot[1] - half : y + spot[1] + half, x + spot[0] - half : x + spot[0] + half, :3].astype(
        int
    )
    return int(((square[..., 2] - square[..., 0] > 60) & (square[..., 2] > 150)).sum())


RING = 40


def test_a_page_opened_from_the_keyboard_takes_the_keyboard_and_gives_it_back(start):
    """`ControlCentre.qml:89-123`: Enter on a chevron puts the keyboard on the page's back button; going back puts it on the chevron."""
    session = start()
    box = card_box(session)
    empty = session.settled()
    request(session, "open")
    overview = later(session, box, empty)
    assert accent_pixels(overview, session, OUTPUT_CHEVRON) < RING, "nothing has the keyboard yet"
    shot = overview
    for _ in range(16):
        session.key("Tab")
        shot = session.settled(box)
        if accent_pixels(shot, session, OUTPUT_CHEVRON) >= RING:
            break
    else:
        raise AssertionError("Tab did not reach the output devices chevron in 16 presses")
    session.screenshot("chevron-focused")
    session.key("Return")
    page = later(session, box, shot)
    session.screenshot("page-from-keyboard")
    assert accent_pixels(page, session, BACK) >= RING, "the page's back button has the keyboard, with the ring"
    session.key("Escape")
    back = later(session, box, page)
    session.screenshot("back-to-the-chevron")
    assert accent_pixels(back, session, OUTPUT_CHEVRON) >= RING, "and the chevron has it again"
    assert accent_pixels(back, session, BACK) < RING
    session.log_report().assert_clean()


def test_a_page_opened_with_the_pointer_leaves_the_keyboard_alone(start):
    session = start()
    box = card_box(session)
    empty = session.settled()
    request(session, "open")
    overview = later(session, box, empty)
    press(session, OUTPUT_CHEVRON)
    page = later(session, box, overview)
    assert accent_pixels(page, session, BACK) < RING, "a click is not the keyboard: no ring on the back button"
    press(session, BACK)
    back = later(session, box, page)
    assert accent_pixels(back, session, OUTPUT_CHEVRON) < RING
    session.log_report().assert_clean()


PARITY_PAGES = [
    ("network", "chevron", NETWORK_CHEVRON),
    ("bluetooth", "chevron", BLUETOOTH_CHEVRON),
    ("sound-output", "chevron", OUTPUT_CHEVRON),
    ("sound-input", "chevron", INPUT_CHEVRON),
    ("display", "page", "display"),
    ("vpn", "page", "vpn"),
    ("power-mode", "page", "power"),
    ("customise", "page", "customise"),
]


def test_full_session_captures_for_the_parity_pairs(start):
    """Full-output captures of the overview and every page, for `parity-control-centre.py`.

    Skipped unless `BINGUX_PARITY_DIR` names a directory. The card is placed as the QML shell's is in the reference session
    (the right edge at x 1871, 49 px in from a 1920 px output: the top bar's control), and each
    capture is written to `$BINGUX_PARITY_DIR/<look>/<case>.png`, where the look is `glass` on the GLES renderer and `flat`
    on the software renderer (no `program` effects, which is the reference's `BINGUX_SOFTWARE_RENDERING=1`).
    """
    out = os.environ.get("BINGUX_PARITY_DIR")
    if not out:
        pytest.skip("BINGUX_PARITY_DIR is not set")
    session = start(mode="1920x1080", bar=True)
    session.card_right = 1871
    folder = Path(out) / ("glass" if session.config.renderer == "gles" else "flat")
    folder.mkdir(parents=True, exist_ok=True)
    box = card_box(session)

    def save(name: str, before) -> object:
        shot = later(session, box, before)
        Image.fromarray(shot.pixels).save(folder / f"{name}.png")
        return shot

    empty = session.settled()
    session.click(session.size[2] - BAR_CLUSTER, 16)
    overview = save("overview", empty)
    for name, how, target in PARITY_PAGES:
        if how == "chevron":
            press(session, target)
        else:
            call(session, "controls::page", target)
        page = save(name, overview)
        session.key("Escape")
        later(session, box, page)
    press(session, POWER_BUTTON)
    save("power-options", overview)
    session.key("Escape")
    session.log_report().assert_clean()


def tailscale_calls(session: Session) -> list[str]:
    path = session.root / "tmp" / "tailscale-calls"
    return path.read_text().splitlines() if path.exists() else []


def json_of(text: str) -> object:
    return json.loads(text)


TURN_BUDGET_US = 5000
NUMBER = re.compile(r"(\w+)=(\d+)")
PLUGIN = re.compile(r'plugin="([\w-]+)"')


def card_turns(session: Session) -> list[tuple[int, int, str]]:
    """Each turn the control centre painted in the log: when it was logged (ms) and its CPU time apart from the picture writes (us)."""
    text = session.gnoblinctl("log", "--json", "--limit", "1000000", check=False, timeout=120)
    found = []
    for line in text.splitlines():
        if not line.startswith("{"):
            continue
        record = json.loads(line)
        message = record.get("message", "")
        if not (message.startswith("shell-turn") or message.startswith("shell: slow turn")):
            continue
        named = PLUGIN.search(record.get("fields", ""))
        if not named or named.group(1) != "control-centre":
            continue
        numbers = {key: int(value) for key, value in NUMBER.findall(message)}
        found.append((int(record["time_ms"]), numbers.get("cpu_us", 0) - numbers.get("write_cpu_us", 0), message))
    return found


def test_the_card_and_every_page_stay_within_the_turn_budget(start):
    """What the control centre costs the plugin thread in a turn (the budget is `design/shell.md`'s): the first open and each page."""
    session = start(timing=True, tailscale=True, shown={"vpn": True})
    time.sleep(3.0)  # the plugin's warm-up turns, as in `test_first_roots.py`
    box = card_box(session, 760)
    marks: list[tuple[str, int, int]] = []

    def phase(name: str, act) -> None:
        began = int(time.time() * 1000)
        act()
        time.sleep(0.8)
        marks.append((name, began, int(time.time() * 1000)))

    shots = {}

    def opened() -> None:
        shots["empty"], shots["overview"] = open_card(session)

    phase("first open", opened)
    overview = shots["overview"]
    for page, spot in [*PAGE_CONTROLS, ("vpn", (372, 308))]:

        def forward(spot=spot) -> None:
            press(session, spot)
            shots["page"] = later(session, box, overview)

        phase(page, forward)
        phase(f"back from {page}", lambda: press(session, BACK))
        later(session, box, shots["page"])
    for page in ("display", "power", "customise"):

        def request_page(page=page) -> None:
            call(session, "controls::page", page)
            shots["page"] = later(session, box, overview)

        phase(page, request_page)
        phase(f"back from {page}", lambda: session.key("Escape"))
        later(session, box, shots["page"])

    every = card_turns(session)
    report = {}
    for name, began, ended in marks:
        inside = [us for at, us, _ in every if began <= at <= ended]
        report[name] = {"turns": len(inside), "worst_us": max(inside, default=0)}
    (session.root / "turn-report.json").write_text(json.dumps(report, indent=2))
    print("\ncontrol-centre plugin-thread turns (cpu apart from picture writes):")
    for name, row in report.items():
        print(f"  {name:<24} turns={row['turns']:>3} worst={row['worst_us'] / 1000:.2f} ms")
    for at, us, line in every:
        if us > TURN_BUDGET_US:
            print(f"  over budget ({us / 1000:.2f} ms): {line}")
    assert every, "the control centre logged its turns"
    # The turns are judged against the machine's stalls (`bxdesktop.logs.judge_turns`, `docs/desktop-testing.md`, "The turn budget"): a
    # kind of turn of the card that is slow more often than the canary's stall rate explains fails, and so does one turn too long
    # for any stall the canary saw.
    session.judge_turns().assert_ok()
    over = {name: row["worst_us"] for name, row in report.items() if row["worst_us"] > TURN_BUDGET_US}
    # On a busy machine every number is inflated by an unknown factor: the counts are a report, and only an idle machine
    # (`BINGUX_BUDGET_GATE=1`, `docs/desktop-testing.md`, "The turn budget") fails the run on a turn over the budget.
    if os.environ.get("BINGUX_BUDGET_GATE") == "1":
        assert not over, f"turns over the {TURN_BUDGET_US} us budget: {over}"


def switch_frames(session: Session, act) -> list[tuple[int, int, int, int]]:
    """The card's (left, top, right, bottom) in every frame the compositor presents from before `act` until the card has settled."""
    recorder = session.frame_recorder()
    recorder.start()
    try:
        time.sleep(0.25)
        act()
        time.sleep(1.2)
    finally:
        frames = recorder.stop()
    x, _ = card_origin(session)
    found = []
    for frame in frames:
        column = frame.shot.pixels[:, x + 40 : x + CARD_WIDTH - 40, :3].astype(int)
        background = frame.shot.pixels[5, 5, :3].astype(int)
        rows = [
            i for i, row in enumerate((abs(column - background).sum(axis=2) > 12).mean(axis=1) > 0.5) if row and i > 20
        ]
        row = frame.shot.pixels[(rows[0] + rows[-1]) // 2, :, :3].astype(int) if rows else None
        if row is None:
            continue
        columns = [i for i, px in enumerate(abs(row - background).sum(axis=1) > 12) if px]
        found.append((columns[0], rows[0], columns[-1] + 1, rows[-1] + 1))
    return found


@pytest.mark.parametrize(
    "act_in, act_out",
    [
        (lambda session: press(session, NETWORK_CHEVRON, settle=0.0), lambda session: press(session, BACK, settle=0.0)),
        (lambda session: call(session, "controls::page", "display"), lambda session: session.key("Escape")),
    ],
    ids=["network", "display"],
)
def test_the_card_changes_size_between_pages_with_its_picture_in_every_presented_frame(start, act_in, act_out):
    """Each frame of a page switch shows one card: its place, size and picture change together, never the old picture stretched.

    The host writes the size and the place of every popup in the transaction of the picture drawn for them, so in every
    frame the card is as wide as at rest, its top is where it rests, and its height is between the two pages' heights: a frame with the
    old picture over the new size, or the new place under the old picture, would show an extent outside them.
    """
    session = start(motion=True)
    box = card_box(session)
    empty = session.settled()
    request(session, "open")
    overview = later(session, box, empty)
    top, bottom = card_extent(overview, session)
    frames = switch_frames(session, lambda: act_in(session))
    page = later(session, box, overview)
    session.screenshot("switch-in")
    _, page_bottom = card_extent(page, session)
    low, high = sorted((bottom, page_bottom))
    back = switch_frames(session, lambda: act_out(session))
    session.screenshot("switch-out")
    assert frames and back, "the compositor presented frames of both switches"
    rest_width = frames[0][2] - frames[0][0]
    for frame_left, frame_top, frame_right, frame_bottom in frames + back:
        assert frame_right - frame_left == rest_width, f"the card is {rest_width} wide in every frame: {frames} {back}"
        assert abs(frame_top - top) <= TOP_EDGE_SLACK, f"the card's top stays at {top}: {frames} {back}"
        assert low - 4 <= frame_bottom <= high + 4, (
            f"the card is between the pages' heights {(low, high)}: {frames} {back}"
        )
    session.log_report().assert_clean()
