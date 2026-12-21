"""The top bar plugin in a real Gnoblin session (design/surfaces/top-bar.md).

Each test starts its own headless Gnoblin with the `top-bar` plugin and `panel-peer`, a stand-in for the plugins that own the other
panels (`shell/tools/panel-peer`): it records every `bingux.panel.request` the bar sends and emits `bingux.panel.opened` and
`closed` on request, which is how a panel of another plugin would close the bar's own popups. What is checked is read from
screenshots (the pill behind a hovered or pressed control, the tooltip, a popup card) and from what the peer heard.

The controls are found from the reference geometry, the offsets of each control's middle from the output's right edge (the left
edge for the search button): the bar is 32 px high and the reference's 1920 px bar puts the bell at 25 px, the Control Centre
cluster at 106 px, the keyboard layout at 190 px and the metrics readout at 310 px from the right.

Differences from the QML shell that remain (the parity pairs are kept outside the repository, with an index), each with its
reason, are listed in `DIFFERENCES` below and checked by nothing: they are what the pairs show.
"""

from __future__ import annotations

import stat
import time

import pytest
from bxdesktop import Session
from bxdesktop.imaging import Screenshot
from bxdesktop.kdl import Block, SessionConfig, program_plugin
from bxdesktop.metricsfeed import MetricsFeed

pytestmark = pytest.mark.needs_gnoblin

BAR_HEIGHT = 32
MODE = "1920x1080@60"

# Offsets of each control's middle: from the right edge (negative) or the left edge (positive), and from the output's middle.
RIGHT = {"bell": 24, "cluster": 78, "keyboard": 135, "metrics": 260}
LEFT = {"search": 24}

DIFFERENCES: list[str] = []


@pytest.fixture(scope="module")
def binaries(plugin_stack):
    bar = plugin_stack.shell_binary("bingux-shell-top-bar")
    peer = plugin_stack.shell_binary("bingux-test-panel-peer")
    if bar is None or peer is None:
        pytest.skip(
            "bingux-shell-top-bar or bingux-test-panel-peer is not built: `cargo build --manifest-path shell/Cargo.toml` "
            "and set BINGUX_SHELL_TARGET"
        )
    return bar, peer


class Launcher:
    """Starts sessions with the bar and the peer, and stops every one it made."""

    def __init__(self, config, stack, artifacts, binaries):
        self.config, self.stack, self.artifacts, self.binaries = config, stack, artifacts, binaries
        self.sessions: list[Session] = []
        self.feeds: list[MetricsFeed] = []

    def start(self, label: str, files: dict[str, bytes | str] | None = None, scale: float = 1) -> Session:
        bar, peer = self.binaries
        session = Session(
            self.stack,
            self.artifacts / label,
            name=label,
            gpu=self.config.getoption("--gpu"),
            desktop="plugins",
            config=SessionConfig(
                renderer=self.config.getoption("--renderer"),
                plugins=(
                    Block("safe-areas", switch=True),
                    program_plugin("top-bar", bar),
                    program_plugin("panel-peer", peer),
                ),
            ),
            services=(),
            home_files=files or {},
        )
        self.sessions.append(session)
        session.start()
        # What the machine would tell the bar: the status daemon's feed (CPU, memory, keyboard layouts) and a connected Wi-Fi link.
        feed = MetricsFeed(session.root / "run" / "bingux" / "metrics-v1.sock")
        feed.start()
        self.feeds.append(feed)
        session.feed = feed
        fake_program(session, "nmcli", "echo wlan0:wifi:connected")
        session.wait_until(lambda: plugin_state(session, "top-bar") == "running", 30, "the top-bar plugin to run")
        session.wait_until(lambda: plugin_state(session, "panel-peer") == "running", 30, "the panel peer to run")
        # The reference geometry: 1920x1080 at the given scale.
        output = session._objects("output")[0]["id"]
        session.gnoblinctl("output", "call", str(output), "apply", f"mode={MODE}", f"scale={scale}")
        session.relayout()
        time.sleep(1.0)
        warm(session)
        return session

    def close(self) -> None:
        for feed in self.feeds:
            feed.close()
        for session in self.sessions:
            session.stop()
            assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


@pytest.fixture
def start(request, plugin_stack, artifact_root, binaries):
    """A function that starts a session with the bar and the peer; every session it made is stopped afterwards."""
    launcher = Launcher(request.config, plugin_stack, artifact_root, binaries)
    yield lambda name="", **options: launcher.start(f"top-bar-{request.node.name}{name}", **options)
    launcher.close()


@pytest.fixture(scope="module")
def shared(request, plugin_stack, artifact_root, binaries):
    """One session for the tests that only look: the bar at rest, hovered and pressed."""
    launcher = Launcher(request.config, plugin_stack, artifact_root, binaries)
    yield launcher.start("top-bar-shared")
    launcher.close()


def warm(session: Session) -> None:
    """Waits until the bar has what a running desktop has: the Wi-Fi link read, and ten seconds of CPU history, which is when
    the readout draws its graph and the controls to its left move. Then the bar stops changing."""
    session.wait_until(
        lambda: session.capture().distinct_colours((width_of(session) - 90, 0, width_of(session) - 66, 32)) > 3,
        30,
        "the Wi-Fi icon",
        interval=0.5,
    )
    time.sleep(max(0.0, 13 - (time.time() - session.feed.started)))
    session.move(width_of(session) // 2, session.size[3] // 2)
    time.sleep(1.0)


def pill_level(shot, session: Session, control: str) -> float:
    """How light the pill behind `control` is: a strip along its top, above the content, which the readout's moving graph never
    reaches. The bar is dark, a hovered pill is lighter and a pressed one lighter again."""
    x, _ = centre(session, control)
    half = 20 if control == "metrics" else 10
    return float(shot.region((x - half, 6, x + half, 9)).mean())


def plugin_state(session: Session, name: str) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == name), {}).get("state")


def fake_program(session: Session, name: str, body: str) -> None:
    """A program in the session's PATH (`/tmp/bin`)."""
    program = session.root / "tmp" / "bin" / name
    program.parent.mkdir(parents=True, exist_ok=True)
    program.write_text(f"#!/bin/sh\n{body}\n")
    program.chmod(program.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


def width_of(session: Session) -> int:
    return session.size[2]


def centre(session: Session, control: str) -> tuple[int, int]:
    """The middle of `control` in global logical pixels."""
    left, top, width, _ = session.size
    if control in LEFT:
        return left + LEFT[control], top + BAR_HEIGHT // 2
    if control == "clock":
        return left + width // 2, top + BAR_HEIGHT // 2
    return left + width - RIGHT[control], top + BAR_HEIGHT // 2


def control_box(session: Session, control: str, half: int = 20) -> tuple[int, int, int, int]:
    x, y = centre(session, control)
    return (x - half, 0, x + half, BAR_HEIGHT)


def bar_box(session: Session) -> tuple[int, int, int, int]:
    return (0, 0, width_of(session), BAR_HEIGHT)


def below_bar(session: Session) -> tuple[int, int, int, int]:
    return (0, BAR_HEIGHT + 2, width_of(session), session.size[3])


def peer(session: Session, function: str, *args: str) -> str:
    return session.gnoblinctl("plugin", "call", f"peer::{function}", *args).strip()


def requests(session: Session) -> list[list[str]]:
    """The panel requests the peer heard since it was last asked, each as its words (panel, action, x, y, w, h, output)."""
    text = peer(session, "requests")
    return [line.split() for line in text.splitlines() if line.strip()]


def idle(session: Session):
    """The bar at rest with the pointer away from it. (It never stops changing: the readout's graph scrolls with the clock.)"""
    session.move(width_of(session) // 2, session.size[3] // 2)
    time.sleep(0.6)
    return session.capture()


def wait_for_tooltip(session: Session, before, control: str, timeout: float = 6.0):
    """A screenshot once a card has appeared under `control` (the tooltip's delay is 500 ms)."""
    x, _ = centre(session, control)
    region = (max(0, x - 200), BAR_HEIGHT + 2, min(width_of(session), x + 200), BAR_HEIGHT + 90)

    def shown():
        shot = session.capture()
        return shot if shot.changed_fraction(before, region) > 0.01 else None

    try:
        return session.wait_until(shown, timeout, f"the tooltip of {control}", interval=0.2)
    except TimeoutError:
        session.screenshot(f"no-tooltip-{control}")
        raise


def popup_shot(session: Session, before):
    """A screenshot once something has appeared under the bar, and stopped moving."""

    def shown():
        return session.capture().changed_fraction(before, below_bar(session)) > 0.002

    session.wait_until(shown, 10, "a popup under the bar", interval=0.2)
    return session.settled(below_bar(session), quiet=0.6)


def gone(session: Session, before, timeout: float = 6.0):
    def closed():
        return session.capture().changed_fraction(before, below_bar(session)) < 0.0005

    session.wait_until(closed, timeout, "the popup to close", interval=0.2)


# ---- the idle bar -----------------------------------------------------------------------------------------------------------


def test_the_idle_bar_is_32_px_high_with_the_search_button_the_clock_and_the_indicators(shared):
    session = shared
    shot = idle(session)
    session.screenshot("idle")
    assert not shot.is_blank(bar_box(session)), "the bar is drawn"
    assert shot.is_blank((0, BAR_HEIGHT + 4, width_of(session), 120)), "nothing is drawn under the bar"
    # Search button at the left, the clock in the middle, the indicator cluster and the bell at the right.
    for control in ("search", "clock", "metrics", "keyboard", "cluster", "bell"):
        assert shot.distinct_colours(control_box(session, control, 10)) > 3, f"{control} draws something"
    session.log_report().assert_clean()


# ---- hover and pressed, with the tooltip -------------------------------------------------------------------------------------

TOOLTIPS = {"bell": True, "clock": False, "cluster": True, "keyboard": True, "metrics": True, "search": False}


@pytest.mark.parametrize("control", list(TOOLTIPS))
def test_hovering_a_control_lights_its_pill_and_shows_its_tooltip_where_the_qml_does(shared, control):
    session = shared
    before = idle(session)
    x, y = centre(session, control)
    session.move(x, y)
    time.sleep(0.4)
    lit = session.capture()
    session.screenshot(f"hover-{control}")
    assert pill_level(lit, session, control) > pill_level(before, session, control) + 3, (
        "the pill appears behind the control"
    )
    if TOOLTIPS[control]:
        shot = wait_for_tooltip(session, before, control)
        shot = session.settled(below_bar(session), quiet=0.6)
        session.screenshot(f"hover-{control}-tooltip")
        assert pill_level(shot, session, control) > pill_level(before, session, control) + 3, (
            "the pill stays while the tooltip shows"
        )
    else:
        time.sleep(0.9)
        assert session.capture().changed_fraction(before, below_bar(session)) < 0.0005, f"{control} has no tooltip"
    session.move(width_of(session) // 2, session.size[3] // 2)
    time.sleep(0.6)
    session.log_report().assert_clean()


@pytest.mark.parametrize("control", list(TOOLTIPS))
def test_pressing_a_control_lightens_its_pill_further(shared, control):
    session = shared
    before = idle(session)
    x, y = centre(session, control)
    session.move(x, y)
    time.sleep(0.4)
    hovered = session.capture()
    session._pointer.send("press left")
    time.sleep(0.4)
    pressed = session.capture()
    session.screenshot(f"pressed-{control}")
    # Let go away from the control, so nothing opens.
    session.move(width_of(session) // 2, session.size[3] // 2)
    session._pointer.send("release left")
    time.sleep(0.5)
    level = lambda shot: pill_level(shot, session, control)  # noqa: E731
    assert level(hovered) > level(before) + 3
    assert level(pressed) > level(hovered) + 1, "the pill is lighter pressed than hovered"
    session.log_report().assert_clean()


# ---- the popups the bar owns ------------------------------------------------------------------------------------------------

OWN_POPUPS = ["clock", "metrics", "keyboard"]


def open_popup(session: Session, control: str, name: str):
    before = idle(session)
    session.click(*centre(session, control))
    shot = popup_shot(session, before)
    session.screenshot(name)
    return before, shot


@pytest.mark.parametrize("control", OWN_POPUPS)
def test_a_click_opens_the_popup_and_the_same_control_closes_it(start, control):
    session = start()
    before, _ = open_popup(session, control, f"popup-{control}")
    session.click(*centre(session, control))
    gone(session, before)
    session.screenshot(f"popup-{control}-closed")
    session.log_report().assert_clean()


@pytest.mark.parametrize("control", OWN_POPUPS)
def test_escape_closes_the_popup(start, control):
    session = start()
    before, _ = open_popup(session, control, f"popup-{control}")
    session.key("Escape")
    gone(session, before)
    session.log_report().assert_clean()


@pytest.mark.parametrize("control", OWN_POPUPS)
def test_a_click_outside_the_popup_closes_it(start, control):
    session = start()
    before, _ = open_popup(session, control, f"popup-{control}")
    session.click(width_of(session) // 2, session.size[3] - 40)
    gone(session, before)
    session.log_report().assert_clean()


# ---- the other panels -------------------------------------------------------------------------------------------------------

PANELS = {"bell": "notifications", "cluster": "controls", "search": "search"}


@pytest.mark.parametrize("control", list(PANELS))
def test_a_control_of_another_plugins_panel_asks_for_it_with_the_controls_rectangle(start, control):
    session = start()
    idle(session)
    requests(session)
    session.click(*centre(session, control))
    heard = session.wait_until(lambda: requests(session), 10, f"the {control} request")
    panel, action, x, y, width, height, output = heard[0]
    assert (panel, action) == (PANELS[control], "toggle")
    middle = centre(session, control)[0]
    assert float(x) <= middle <= float(x) + float(width), "the rectangle holds the control's middle"
    assert 0 <= float(y) and float(y) + float(height) <= BAR_HEIGHT + 1, "and lies in the bar"
    assert output, "and names the output"
    session.log_report().assert_clean()


@pytest.mark.parametrize("control", OWN_POPUPS)
def test_a_panel_another_plugin_opened_closes_the_popup(start, control):
    session = start()
    before, _ = open_popup(session, control, f"popup-{control}")
    peer(session, "opened", "controls")
    gone(session, before)
    session.screenshot(f"popup-{control}-replaced")
    session.log_report().assert_clean()


def test_the_control_of_a_panel_another_plugin_opened_looks_selected_until_it_closes(start):
    session = start()
    before = idle(session)
    peer(session, "opened", "notifications")
    lit = session.settled(bar_box(session), quiet=0.6)
    session.screenshot("selected-bell")
    assert lit.changed_fraction(before, control_box(session, "bell", 16)) > 0.02
    peer(session, "closed", "notifications")
    after = session.settled(bar_box(session), quiet=0.6)
    assert after.changed_fraction(before, control_box(session, "bell", 16)) < 0.005
    session.log_report().assert_clean()


def test_the_bar_s_popup_closes_the_one_that_was_open_before_it(start):
    session = start()
    before, first = open_popup(session, "clock", "popup-clock")
    session.click(*centre(session, "metrics"))
    shot = session.settled(below_bar(session), quiet=0.6)
    session.screenshot("popup-metrics-after-calendar")
    assert shot.changed_fraction(first, below_bar(session)) > 0.01, "the metrics popup replaced the calendar"
    session.log_report().assert_clean()


# ---- the tooltip follows the words ------------------------------------------------------------------------------------------


def test_a_tooltip_whose_words_change_while_the_pointer_rests_shows_the_new_ones(start):
    session = start()
    before = idle(session)
    x, y = centre(session, "bell")
    session.move(x, y)
    first = wait_for_tooltip(session, before, "bell")
    session.screenshot("bell-tooltip-0")
    time.sleep(0.5)
    peer(session, "count", "3")

    def changed():
        shot = session.capture()
        return (
            shot if shot.changed_fraction(first, (x - 200, BAR_HEIGHT + 2, x + 40, BAR_HEIGHT + 90)) > 0.002 else None
        )

    session.wait_until(changed, 6, "the tooltip to say 3 unread notifications", interval=0.2)
    session.screenshot("bell-tooltip-3")
    session.log_report().assert_clean()


# ---- the metrics popup's pages ----------------------------------------------------------------------------------------------

UNITS = (
    '[{"unit":"alpha.service","description":"Alpha daemon","sub":"running"},'
    '{"unit":"beta.service","description":"Beta job","sub":"failed"},'
    '{"unit":"gamma.service","description":"Gamma helper","sub":"dead"}]'
)


def fake_systemctl(session: Session) -> None:
    """A `systemctl` that lists three units and records every other call in `/tmp/systemctl.log`."""
    fake_program(
        session,
        "systemctl",
        f'case "$*" in\n*list-units*) echo \'{UNITS}\' ;;\n*) echo "$@" >> /tmp/systemctl.log ;;\nesac',
    )


def systemctl_calls(session: Session) -> list[str]:
    log = session.root / "tmp" / "systemctl.log"
    return log.read_text().splitlines() if log.exists() else []


def find_on_screen(session: Session, phrase: str, region=None, timeout: float = 15.0):
    """The box of `phrase` under the bar once it can be read there."""
    region = region or below_bar(session)

    def found():
        return session.capture().find_text(phrase, region)

    return session.wait_until(found, timeout, f"{phrase!r} on the screen", interval=0.5)


def open_page(session: Session, page: str):
    """Opens the metrics popup, if it is not open, and chooses its `page` tab. Returns the popup's box found by OCR of the tab."""
    box = find_on_screen(session, page, (0, BAR_HEIGHT, width_of(session), 200))
    session.click(box[0] + (box[2] - box[0]) // 2, box[1] + (box[3] - box[1]) // 2, settle=0.8)
    return box


def test_the_metrics_popup_has_the_overview_processes_and_services_pages(start):
    session = start()
    fake_systemctl(session)
    open_popup(session, "metrics", "popup-metrics-overview")
    for page in ("Processes", "Services"):
        before = session.capture()
        open_page(session, page)
        shot = session.settled(below_bar(session), quiet=0.8)
        session.screenshot(f"popup-metrics-{page.lower()}")
        assert shot.changed_fraction(before, below_bar(session)) > 0.01, f"the {page} page replaces the overview"
    find_on_screen(session, "alpha.service")
    session.log_report().assert_clean()


def test_a_list_that_could_not_be_read_is_a_message_with_try_again_not_an_empty_table(start):
    session = start()
    fake_program(session, "systemctl", "echo 'Failed to connect to bus' >&2\nexit 1")
    open_popup(session, "metrics", "popup-metrics-overview")
    open_page(session, "Services")
    find_on_screen(session, "Could not read services")
    session.screenshot("popup-metrics-services-error")
    # With the manager back, Try again fills the table.
    fake_systemctl(session)
    box = find_on_screen(session, "Try again")
    session.click(box[0] + (box[2] - box[0]) // 2, box[1] + (box[3] - box[1]) // 2, settle=0.8)
    find_on_screen(session, "alpha.service")
    session.screenshot("popup-metrics-services-recovered")
    session.log_report().assert_clean()


def test_the_overview_scrollbar_is_hidden_at_rest_and_shows_when_the_pointer_is_over_the_page(start):
    session = start()
    open_popup(session, "metrics", "popup-metrics-overview")
    # The card's right edge is 164 px from the output's (the reference geometry); the bar sits 8 px inside it, over the content.
    strip = (width_of(session) - 190, BAR_HEIGHT + 90, width_of(session) - 178, BAR_HEIGHT + 330)
    session.move(width_of(session) // 2, session.size[3] - 40)
    time.sleep(6)
    rest = session.capture()
    session.screenshot("popup-metrics-overview-rest")
    session.move(width_of(session) - 400, BAR_HEIGHT + 300)
    time.sleep(0.8)
    over = session.capture()
    session.screenshot("popup-metrics-overview-hover")
    assert over.changed_fraction(rest, strip) > 0.15, "the scrollbar's thumb appears under the pointer"
    session.log_report().assert_clean()


# ---- the keyboard layout menu -----------------------------------------------------------------------------------------------


def test_the_keyboard_menu_lists_the_layouts_and_a_choice_that_fails_says_so_under_them(start):
    session = start()
    open_popup(session, "keyboard", "popup-keyboard")
    # Tesseract reads the heading's small muted text against the lit row's selection fill badly: the heading is read on its own in
    # a band that holds nothing else, where it reads its last word reliably, and the lit row's label in the band under it.
    x, _ = centre(session, "keyboard")
    find_on_screen(session, "layout", (x - 260, BAR_HEIGHT + 2, x + 130, BAR_HEIGHT + 52))
    find_on_screen(session, "English (US)", (x - 260, BAR_HEIGHT + 52, x + 130, BAR_HEIGHT + 102))
    for phrase in ("English (UK)", "German"):
        find_on_screen(session, phrase, below_bar(session))
    box = find_on_screen(session, "German", below_bar(session))
    session.click(box[0] + (box[2] - box[0]) // 2, box[1] + (box[3] - box[1]) // 2, settle=1.0)
    # The compositor's input sources cannot be selected from a plugin yet: the menu opens again with the failure.
    find_on_screen(session, "Could not change keyboard layout", below_bar(session))
    session.screenshot("popup-keyboard-failed")
    session.log_report().assert_clean()


# ---- the tray ---------------------------------------------------------------------------------------------------------------

ORANGE = (255, 122, 0)


@pytest.fixture
def tray_item(plugin_stack):
    """The fake StatusNotifierItem (`shell/tools/tray-item`): a program that serves an orange icon and a menu, and logs its calls."""
    program = plugin_stack.shell_binary("bingux-test-tray-item")
    if program is None:
        pytest.skip(
            "bingux-test-tray-item is not built: `cargo build --manifest-path shell/Cargo.toml` and set BINGUX_SHELL_TARGET"
        )
    return program


def tray_calls(session: Session) -> list[str]:
    log = session.root / "tmp" / "tray.log"
    return log.read_text().splitlines() if log.exists() else []


def tray_icon(session: Session) -> tuple[int, int]:
    """The middle of the fake item's icon in the bar, once it is drawn."""

    def found():
        box = session.capture().find_colour(ORANGE, 40, bar_box(session))
        return box

    try:
        box = session.wait_until(found, 20, "the tray item's icon in the bar", interval=0.5)
    except TimeoutError:
        session.screenshot("no-tray-icon")
        raise
    return (box[0] + box[2]) // 2, (box[1] + box[3]) // 2


def test_a_tray_item_shows_its_icon_takes_the_three_clicks_and_the_wheel_and_opens_its_menu(start, tray_item):
    session = start()
    session.spawn([str(tray_item), "/tmp/tray.log"], name="tray-item")
    x, y = tray_icon(session)
    session.screenshot("tray-icon")
    # Resting on the icon shows the item's title under it.
    session.move(x, y)
    find_on_screen(session, "Fake Tray", below_bar(session))
    session.screenshot("tray-tooltip")
    session.click(x, y)
    session.wait_until(
        lambda: any(call.startswith("Activate") for call in tray_calls(session)), 6, "the item to be activated"
    )
    session.click(x, y, button="middle")
    session.wait_until(
        lambda: any(call.startswith("SecondaryActivate") for call in tray_calls(session)),
        6,
        "the item's secondary action",
    )
    session.scroll(1)
    session.wait_until(
        lambda: any(call.startswith("Scroll") for call in tray_calls(session)), 6, "the wheel to reach the item"
    )

    # A right click opens the item's menu under it.
    before = idle(session)
    session.click(x, y, button="right")
    popup_shot(session, before)
    for phrase in ("Open Fake", "Mute all", "More"):
        find_on_screen(session, phrase, below_bar(session))
    session.screenshot("tray-menu")
    box = find_on_screen(session, "More", below_bar(session))
    session.click(box[0] + (box[2] - box[0]) // 2, box[1] + (box[3] - box[1]) // 2, settle=0.8)
    find_on_screen(session, "Sub entry", below_bar(session))
    find_on_screen(session, "Back", below_bar(session))
    session.screenshot("tray-submenu")
    box = find_on_screen(session, "Sub entry", below_bar(session))
    session.click(box[0] + (box[2] - box[0]) // 2, box[1] + (box[3] - box[1]) // 2, settle=0.8)
    session.wait_until(lambda: "Event 5 clicked" in tray_calls(session), 6, "the entry's click to reach the item")
    gone(session, before)
    session.log_report().assert_clean()


def test_a_tray_item_that_names_no_icon_and_calls_itself_tailscale_draws_the_built_in_glyph(start, tray_item):
    session = start()
    before = idle(session)
    session.spawn([str(tray_item), "/tmp/tray.log", "--no-icon"], name="tray-item")
    session.wait_until(
        lambda: session.capture().changed_fraction(before, bar_box(session)) > 0.001,
        20,
        "the item's glyph in the bar",
        interval=0.5,
    )
    shot = session.settled(bar_box(session), quiet=0.6)
    session.screenshot("tray-glyph")
    # The glyph is a 16 px square of five accent shapes (a stem, a bar and three dots; the dots reach 18 px), not an orange icon.
    # It is the left-most coloured thing right of the clock: the tray comes first in the right zone.
    left, top, right, bottom = bar_box(session)
    pixels = shot.pixels[top:bottom, (left + right) // 2 : right].astype(int)
    coloured = (pixels.max(axis=2) - pixels.min(axis=2)) > 80
    columns = coloured.any(axis=0).nonzero()[0]
    start_at = columns[0]
    end_at = start_at
    for column in columns:
        if column - end_at > 3:
            break
        end_at = column
    rows = coloured[:, start_at : end_at + 1].any(axis=1).nonzero()[0]
    assert 14 <= end_at - start_at + 1 <= 20, f"the glyph is about 16 px wide, its columns are {start_at} to {end_at}"
    assert 14 <= rows.max() - rows.min() + 1 <= 20, (
        f"the glyph is about 16 px high, its rows are {rows.min()} to {rows.max()}"
    )
    assert shot.find_colour(ORANGE, 40, bar_box(session)) is None, "no orange icon"
    session.log_report().assert_clean()


# ---- the calendar's keys and its slide ---------------------------------------------------------------------------------------

# Fractions of the card's pixels (differing by more than 8 in a channel): what the checks below ask at least, each under a third to
# a half of what was measured (see the comments at the checks).
DAY_CHANGED = 0.0005
MONTH_CHANGED = 0.007
SLIDING = 0.005


def calendar_box(session: Session) -> tuple[int, int, int, int]:
    """The calendar card: 384 px wide under the middle of the bar, the whole height below the bar."""
    middle = width_of(session) // 2
    return (middle - 192, BAR_HEIGHT + 2, middle + 192, session.size[3])


def crop(shot: Screenshot, box: tuple[int, int, int, int]) -> Screenshot:
    return Screenshot(shot.path, shot.region(box))


def picture_between_months(session: Session, key: str, presses: int = 10) -> Screenshot:
    """A picture of the card taken while the grid is between two months, which no timing can make miss.

    A press while the grid slides starts the next slide from the start, so from the first press to 240 ms after the last the grid
    is never at rest, and whatever the bar last drew in that time shows it between two months. `key` is pressed `presses` times,
    100 ms apart, then the bar is stopped (SIGSTOP) so that what it last drew stays on the screen, and the card is photographed
    once the compositor is idle again: a picture taken while the grid is moving waits for the compositor, and on gles comes
    after the slide. The bar runs on afterwards. The key presses, the stop and the picture run in one process in the session.
    """
    pid = session.run(["pgrep", "-x", "bingux-shell-to"]).stdout.split()[0]
    left, top, right, bottom = calendar_box(session)
    region = f"{left},{top} {right - left}x{bottom - top}"
    script = (
        f"p=0; while [ $p -lt {presses} ]; do wtype -k {key}; p=$((p+1)); sleep 0.1; done; "
        f"kill -STOP {pid}; sleep 0.6; grim -t ppm -g '{region}' /tmp/between.ppm; kill -CONT {pid}"
    )
    session.run(["sh", "-c", script], display=True)
    return Screenshot.open(session.root / "tmp" / "between.ppm")


def test_the_calendar_keys_move_the_day_and_the_month_and_escape_closes_it(request, start):
    session = start()
    before, opened = open_popup(session, "clock", "popup-calendar")
    card = calendar_box(session)
    session.key("Right")
    moved = session.settled(card, quiet=0.6)
    session.screenshot("popup-calendar-next-day")
    # The QML marks no cell for a day chosen by the keys (the ring is for the Tab key): the heading under the grid names the day
    # and the Today button lights, which is all that changes. Measured on gles: 0.0016 of the card's pixels differ.
    assert moved.changed_fraction(opened, card) > DAY_CHANGED, "the arrow moved the selected day"
    # Page Down is the next month: the grid slides sideways and the new month's days are drawn. Pressed ten times in a row, the
    # grid is between months for a second and the bar is held there for the picture.
    between = picture_between_months(session, "Next")
    settled = session.settled(card, quiet=0.6)
    session.screenshot("popup-calendar-next-month")
    # Measured on software and gles: the month after the keys differs from the one before in 0.0149 to 0.0157 of the card's pixels,
    # and the picture between months from both of them in 0.010 to 0.021.
    box = (0, 0, card[2] - card[0], card[3] - card[1])
    from_before = between.changed_fraction(crop(moved, card), box)
    from_after = between.changed_fraction(crop(settled, card), box)
    (session.artefacts / "slide-measure.txt").write_text(
        f"day {moved.changed_fraction(opened, card):.5f} month {settled.changed_fraction(moved, card):.5f}\n{from_before:.5f} {from_after:.5f}\n"
    )
    assert settled.changed_fraction(moved, card) > MONTH_CHANGED, "the month changed"
    # On gles no picture of the bar between months can be had: the compositor answers a capture only when it is idle, and the bar
    # stopped mid-slide still shows its last frame as the end of the slide (three runs on gles: the picture equalled the last
    # month every time), so the slide is held to what the component test draws frame by frame (`tests/calendar_motion.rs`) and, on software,
    # to this picture (ten runs of ten: the picture differed from both months by 0.010 to 0.021).
    if request.config.getoption("--renderer") == "software":
        assert from_before > SLIDING and from_after > SLIDING, "the grid was between the two months in the picture"
    session.key("Escape")
    gone(session, before)
    session.log_report().assert_clean()
