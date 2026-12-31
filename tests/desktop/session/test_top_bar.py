"""The top bar plugin in a real Gnoblin session (design/surfaces/top-bar.md).

Each test starts its own headless Gnoblin with the `top-bar` plugin and `panel-peer`, a stand-in for the plugins that own the other
panels (`shell/tools/panel-peer`): it records every `bingux.panel.request` the bar sends and emits `bingux.panel.opened` and
`closed` on request, which is how a panel of another plugin would close the bar's own popups. What is checked is read from
screenshots (the pill behind a hovered or pressed control, the tooltip, a popup card) and from what the peer heard.

The controls are found from the reference geometry, the offsets of each control's middle from the output's right edge (the left
edge for the search button): the bar is 32 px high and the reference's 1920 px bar puts the bell at 25 px, the Control Centre
cluster at 106 px and the metrics readout at 310 px from the right. A session that configures no `input-sources` lists no keyboard
layouts, so the selector is `--` (about 43 px, 8 px narrower than the reference's, which holds a layout's name) and the readout sits
`SELECTOR_DASHES` farther from the edge than with no selector; the layout tests configure layouts and find the selector by what the
Super+Space cycle changes.

Differences from the QML shell that remain (the parity pairs are kept outside the repository, with an index), each with its
reason, are listed in `DIFFERENCES` below and checked by nothing: they are what the pairs show.
"""

from __future__ import annotations

import json
import stat
import time

import pytest
from bxdesktop import Session
from bxdesktop.kdl import Block, SessionConfig, native_plugin
from bxdesktop.metricsfeed import MetricsFeed
from bxdesktop.session import slowed_programs

pytestmark = pytest.mark.needs_gnoblin

BAR_HEIGHT = 32
MODE = "1920x1080@60"

# Offsets of each control's middle: from the right edge (negative) or the left edge (positive), and from the output's middle.
# The selector that a session with no layouts draws is `--`: 16 px of padding each side of two hyphens of the 14 px label, 43 px, and
# the 2 px gap. The readout's middle is that much farther from the edge than with no selector.
SELECTOR_DASHES = 45
RIGHT = {"bell": 24, "cluster": 78, "metrics": 207 + SELECTOR_DASHES}
LEFT = {"search": 24}

DIFFERENCES: list[str] = []


@pytest.fixture(scope="module")
def binaries(plugin_stack):
    bar = plugin_stack.shell_plugin("bingux-shell-top-bar")
    peer = plugin_stack.shell_plugin("bingux-test-panel-peer")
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

    def start(
        self,
        label: str,
        files: dict[str, bytes | str] | None = None,
        scale: float = 1,
        programs: dict[str, str] | None = None,
        layouts: tuple[str, ...] = (),
        metrics: bool = True,
    ) -> Session:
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
                    native_plugin("top-bar", bar, metrics=metrics),
                    native_plugin("panel-peer", peer),
                ),
                blocks=(
                    (
                        Block(
                            "input-sources",
                            children=tuple(Block(f'source "{id}"', (("type", "xkb"),)) for id in layouts),
                        ),
                    )
                    if layouts
                    else ()
                ),
            ),
            services=(),
            home_files=files or {},
            programs=programs or {},
        )
        self.sessions.append(session)
        session.start()
        # What the machine would tell the bar: the status daemon's feed (CPU, memory, hardware) and a connected Wi-Fi link.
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


def wait_for_pill(session: Session, control: str, above: float, margin: float = 3.0, timeout: float = 6.0):
    """A screenshot once the pill behind `control` is lighter than `above` by more than `margin`.

    The pill fades in over 120 ms, and a picture of a loaded session waits for the compositor, so when it shows depends on the
    machine: on gles the first hover of a session took 0.3 to 0.55 s to show in three runs on the busy box, and a fixed sleep of
    0.4 s missed it once in four.
    """

    def lit():
        shot = session.capture()
        return shot if pill_level(shot, session, control) > above + margin else None

    try:
        return session.wait_until(lit, timeout, f"the pill behind {control}", interval=0.1)
    except TimeoutError:
        session.screenshot(f"no-pill-{control}")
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
    for control in ("search", "clock", "metrics", "cluster", "bell"):
        assert shot.distinct_colours(control_box(session, control, 10)) > 3, f"{control} draws something"
    session.log_report().assert_clean()


# ---- hover and pressed, with the tooltip -------------------------------------------------------------------------------------

TOOLTIPS = {"bell": True, "clock": False, "cluster": True, "metrics": True, "search": False}


@pytest.mark.parametrize("control", list(TOOLTIPS))
def test_hovering_a_control_lights_its_pill_and_shows_its_tooltip_where_the_qml_does(shared, control):
    session = shared
    before = idle(session)
    x, y = centre(session, control)
    session.move(x, y)
    wait_for_pill(session, control, pill_level(before, session, control))
    session.screenshot(f"hover-{control}")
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
    hovered = wait_for_pill(session, control, pill_level(before, session, control))
    session._pointer.send("press left")
    wait_for_pill(session, control, pill_level(hovered, session, control), margin=1.0)
    session.screenshot(f"pressed-{control}")
    # Let go away from the control, so nothing opens.
    session.move(width_of(session) // 2, session.size[3] // 2)
    session._pointer.send("release left")
    time.sleep(0.5)
    session.log_report().assert_clean()


# ---- the popups the bar owns ------------------------------------------------------------------------------------------------

OWN_POPUPS = ["clock", "metrics"]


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
    """The pointer is away from the control when the other plugin's panel opens, as it is when the user pressed that panel's own
    control. A pointer left on the metrics control brings its tooltip back once the popup is gone (`shell.qml` shows the tooltip
    while the pill is hovered and its popup is down), and the tooltip is a change under the bar too: the check for the closed
    popup then passes only if it looks before the tooltip's 500 ms delay ends."""
    session = start()
    before, _ = open_popup(session, control, f"popup-{control}")
    session.move(width_of(session) // 2, session.size[3] // 2)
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


def test_a_slow_fontconfig_does_not_hold_the_plugin_thread(start):
    """`fc-list` takes 1.5 s each time it runs, as it does on a loaded machine with a cold cache. The bar's first build measures text,
    which names the interface and the monospace family. The warm-up thread waits for the child that finds them; the plugin thread,
    which every plugin shares, must not wait for it, and the log has no callback that was asleep (`bxdesktop.logs`)."""
    session = start(programs=slowed_programs("fc-list:1500"))
    session.screenshot("slow-fontconfig")
    assert "ran past its" not in session.tail("gnoblin.log", 1_000_000), (
        "a callback of the plugin thread ran past its budget"
    )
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
    # The card's right edge is 156 px from the output's (164 in the reference geometry: the selector of `--` is narrower than the
    # reference's by about 8 px); the bar sits 8 px inside it, over the content.
    strip = (width_of(session) - 182, BAR_HEIGHT + 90, width_of(session) - 170, BAR_HEIGHT + 330)
    session.move(width_of(session) // 2, session.size[3] - 40)
    time.sleep(6)
    rest = session.capture()
    session.screenshot("popup-metrics-overview-rest")
    session.move(width_of(session) - 392, BAR_HEIGHT + 300)
    time.sleep(0.8)
    over = session.capture()
    session.screenshot("popup-metrics-overview-hover")
    assert over.changed_fraction(rest, strip) > 0.15, "the scrollbar's thumb appears under the pointer"
    session.log_report().assert_clean()


# ---- the keyboard layout selector -------------------------------------------------------------------------------------------


def test_a_seat_that_lists_no_layouts_draws_the_selector_as_dashes_that_choose_nothing(shared):
    """`InputSourceSelector.qml:26-31`: with a desktop state and no layout the selector reads `--` and `canSelect` is false: it has no
    tooltip, and Super+Space opens no menu. The readout sits beside it, and its tooltip is the readout's."""
    session = shared
    before = idle(session)
    x, y = centre(session, "metrics")
    session.move(x, y)
    wait_for_tooltip(session, before, "metrics")
    shot = session.settled(below_bar(session), quiet=0.6)
    session.screenshot("hover-metrics-beside-the-empty-selector")
    assert shot.find_text("Super + Space to switch", box=below_bar(session)) is None, "no selector tooltip"
    find_on_screen(session, "System monitors", below_bar(session))
    quiet = idle(session)
    session.key("Super_L", "space", settle=0.8)
    assert session.capture().changed_fraction(quiet, below_bar(session)) < 0.0005, (
        "no menu opens for a list with no layout"
    )
    session.log_report().assert_clean()


def layout_bar(session: Session):
    """The bar's right half, which holds the selector, once the pointer is away: with the readout off nothing there changes by itself."""
    session.move(width_of(session) // 2, session.size[3] // 2)
    time.sleep(0.6)
    return session.capture().region(layout_box(session)).astype(int)


def layout_box(session: Session) -> tuple[int, int, int, int]:
    return (width_of(session) // 2 + 150, 2, width_of(session) - 4, BAR_HEIGHT - 2)


def layout_differs(session: Session, other) -> bool:
    return bool((abs(layout_bar(session) - other).max(axis=-1) > 12).any())


def selector_middle(before, after, session: Session) -> int:
    """The x of the middle of what changed between two pictures of the bar's right half: the selector's label."""
    columns = (abs(after - before).max(axis=-1) > 12).any(axis=0).nonzero()[0]
    return layout_box(session)[0] + int(columns.min() + columns.max()) // 2


def test_super_space_cycles_the_keyboard_layouts_and_the_selector_shows_the_one_in_use(start):
    """`InputSourceSelector.qml:105-143`: Super+Space moves to the next layout and Super+Shift+Space to the one before, both wrapping;
    the selector's label is the layout in use."""
    session = start(layouts=("us", "de", "fr"), metrics=False)
    first = layout_bar(session)
    session.key("Super_L", "space")
    session.wait_until(lambda: layout_differs(session, first), 10, "the label to change after Super+Space")
    second = layout_bar(session)
    session.key("Super_L", "space")
    session.wait_until(lambda: layout_differs(session, second), 10, "the label to change again")
    third = layout_bar(session)
    assert layout_differs(session, first), "the third layout is not the first"
    session.key("Super_L", "space")
    session.wait_until(lambda: not layout_differs(session, first), 10, "the cycle to wrap round to the first layout")
    session.key("Super_L", "Shift_L", "space")
    session.wait_until(lambda: not layout_differs(session, third), 10, "Shift to go back to the last layout")
    session.screenshot("layout-last")
    session.log_report().assert_clean()


def call_export(session: Session, name: str, *arguments: str) -> dict:
    """What `gnoblinctl plugin call NAME` answers, read as the JSON text the bar's exports give."""
    answer = session._gnoblin_json("plugin", "call", "--", name, *arguments)["answer"]
    return json.loads(answer) if isinstance(answer, str) else answer


def current_layout(session: Session) -> str:
    return call_export(session, "top-bar::keyboard")["currentInputSource"]["id"]


def test_a_client_outside_the_session_lists_the_layouts_and_selects_one_through_the_bars_exports(start):
    """`top-bar::keyboard` answers the seat's layouts and the one in use; `top-bar::keyboard-select TYPE ID` makes the seat switch
    (the lock screen, which is not a plugin, reads and changes the layout this way), and a layout the list lacks is refused."""
    session = start(layouts=("us", "de", "fr"), metrics=False)
    listed = call_export(session, "top-bar::keyboard")
    assert listed["desktopStateAvailable"] is True
    assert [source["id"] for source in listed["inputSources"]] == ["us", "de", "fr"]
    assert {source["type"] for source in listed["inputSources"]} == {"xkb"}
    assert all(source["shortName"] and source["displayName"] for source in listed["inputSources"])
    assert current_layout(session) == "us"
    first = layout_bar(session)
    assert call_export(session, "top-bar::keyboard-select", "xkb", "de") == {"ok": True}
    session.wait_until(lambda: current_layout(session) == "de", 10, "the seat to switch to the second layout")
    session.wait_until(lambda: layout_differs(session, first), 10, "the bar's selector to follow the seat")
    refused = call_export(session, "top-bar::keyboard-select", "xkb", "zz")
    assert refused["ok"] is False and "zz" in refused["error"], refused
    assert current_layout(session) == "de", "a refused choice leaves the layout"
    session.log_report().assert_clean()


def test_the_selector_names_the_layout_in_its_tooltip_and_a_click_opens_the_menu_of_them(start):
    """The tooltip says the layout's name and "Super + Space to switch"; a press on the selector opens the menu (a heading and a row for
    each layout, the one in use ticked), and choosing a row changes the layout."""
    session = start(layouts=("us", "de", "fr"), metrics=False)
    first = layout_bar(session)
    session.key("Super_L", "space")
    session.wait_until(lambda: layout_differs(session, first), 10, "the label to change after Super+Space")
    german = layout_bar(session)
    x = selector_middle(first, german, session)
    before = idle(session)
    session.move(x, BAR_HEIGHT // 2)
    under = (x - 200, BAR_HEIGHT + 2, x + 200, BAR_HEIGHT + 90)
    session.wait_until(
        lambda: session.capture().changed_fraction(before, under) > 0.01, 6, "the selector's tooltip", interval=0.2
    )
    find_on_screen(session, "German", below_bar(session))
    find_on_screen(session, "Super + Space to switch", below_bar(session))
    session.click(x, BAR_HEIGHT // 2, settle=0.8)
    heading = find_on_screen(session, "Keyboard layout", below_bar(session))
    assert heading is not None
    french = find_on_screen(session, "French", below_bar(session))
    session.click((french[0] + french[2]) // 2, (french[1] + french[3]) // 2, settle=0.8)
    session.wait_until(lambda: layout_differs(session, german), 10, "the label to change to the chosen layout")
    session.wait_until(
        lambda: session.capture().changed_fraction(before, below_bar(session)) < 0.0005, 10, "the menu to close"
    )
    session.log_report().assert_clean()


LAYOUT_ROWS = ("English", "German", "French", "Spanish")
# The layouts menu's rows (the desk menu's compact list): the first row's middle is 33 px under the heading's, and each is 40 px.
FIRST_ROW_BELOW_HEADING = 33
ROW_PITCH = 40


def lit_layout_row(session: Session, names: tuple[str, ...] = LAYOUT_ROWS) -> str | None:
    """The row of the open layouts menu that has the selection fill: the one whose fill, in the empty part of the row between its
    label and its tick, is lighter than every other row's by more than a few levels. None while the menu is not up or none stands
    out. Only the heading is read by OCR: Tesseract does not find the label of the lit row on its fill."""
    shot = session.capture()
    heading = shot.find_text("Keyboard layout", below_bar(session))
    if heading is None:
        return None
    middle = (heading[1] + heading[3]) // 2
    levels: dict[str, float] = {}
    for index, name in enumerate(names):
        row = middle + FIRST_ROW_BELOW_HEADING + ROW_PITCH * index
        levels[name] = float(shot.region((heading[0] + 120, row - 8, heading[0] + 160, row + 8)).mean())
    lit = max(levels, key=levels.get)
    others = max(level for name, level in levels.items() if name != lit)
    return lit if levels[lit] - others > 6 else None


def test_super_space_holds_the_layout_menu_open_while_super_is_down_and_closes_it_when_super_is_let_go(start):
    """`InputSourceSelector.qml:105-143`: Super+Space opens the menu at the layout it chooses and each further Space lights the next
    row and chooses it; letting Super go closes the menu and the layout stays. The plugin hears the release through an input
    filter it takes only while the menu is held."""
    session = start(layouts=("us", "de", "fr", "es"), metrics=False)
    first = layout_bar(session)
    before = idle(session)
    session.key_down("Super_L")
    try:
        session.key_tap("space")
        session.wait_until(
            lambda: lit_layout_row(session) == "German", 10, "the menu to light German after the first Space"
        )
        find_on_screen(session, "Keyboard layout", below_bar(session))
        session.wait_until(lambda: layout_differs(session, first), 10, "the label to change to German")
        german = layout_bar(session)
        session.key_tap("space")
        session.wait_until(
            lambda: lit_layout_row(session) == "French", 10, "the light to move to French after the second Space"
        )
        session.wait_until(lambda: layout_differs(session, german), 10, "the label to change to French")
        session.screenshot("layout-menu-held")
        assert lit_layout_row(session) == "French", "the menu is still up while Super is down"
    finally:
        session.key_up("Super_L")
    session.wait_until(
        lambda: session.capture().changed_fraction(before, below_bar(session)) < 0.0005,
        10,
        "the menu to close when Super is let go",
    )
    # The selector's pill is lit while the menu is held and unlit after it, so the layout in use is read from the seat.
    assert current_layout(session) == "fr", "the layout reached stays when Super is let go"
    assert layout_differs(session, first), "the label is not the first layout's"
    session.log_report().assert_clean()


def test_a_quick_tap_of_super_space_moves_one_layout_and_leaves_no_menu_open(start):
    """Super let go before the plugin has turned to the press must not leave the menu up: the filter that follows the Super keys is
    always on, so the release is known when the press is handled. Three quick taps from three layouts are three steps."""
    session = start(layouts=("us", "de", "fr"), metrics=False)
    first = layout_bar(session)
    before = idle(session)
    for step in range(1, 4):
        session.key_down("Super_L", settle=0.0)
        session.key_tap("space", settle=0.0)
        session.key_up("Super_L", settle=0.0)
        time.sleep(1.0)
        back = step == 3
        assert layout_differs(session, first) != back, (
            f"after tap {step} the label is {'the first' if back else 'another'} layout"
        )
        closed = session.capture().changed_fraction(before, below_bar(session)) < 0.0005
        assert closed, f"the menu is closed after tap {step}"
    session.log_report().assert_clean()


def test_presses_of_space_that_come_while_a_choice_is_awaited_are_not_lost(start):
    """`InputSourceSelector.qml:88-102`: a layout chosen while a call is out waits in one place, and the press that came last is
    the one sent when the call returns. Three presses sent together from the first of four layouts end on the fourth.

    The selector looks selected while its menu is up, so a picture is only compared with one taken in the same state: the walk
    through the layouts with Super held compares each with the one before, and the layouts that end with the menu closed are
    compared with pictures of them taken with it closed."""
    session = start(layouts=("us", "de", "fr", "es"), metrics=False)
    session.key_down("Super_L")
    try:
        pictures = [layout_bar(session)]
        for _ in range(3):
            session.key_tap("space")
            last = pictures[-1]
            session.wait_until(
                lambda last=last: layout_differs(session, last), 10, "the label to change to the next layout"
            )
            pictures.append(layout_bar(session))
        session.key_tap("space")
        session.wait_until(
            lambda: lit_layout_row(session) == "English", 10, "the cycle to wrap round to the first layout"
        )
    finally:
        session.key_up("Super_L")
    session.wait_until(lambda: lit_layout_row(session) is None, 10, "the menu to close")
    first = layout_bar(session)
    # The fourth layout with no menu up, for the burst to be checked against.
    for _ in range(3):
        session.key("Super_L", "space")
    spanish = layout_bar(session)
    assert layout_differs(session, first), "three steps from the first layout is another one"
    session.key("Super_L", "space")
    session.wait_until(
        lambda: not layout_differs(session, first), 10, "the cycle to wrap round to the first layout again"
    )
    session.key_down("Super_L", settle=0.3)
    try:
        for _ in range(3):
            session.key_tap("space", settle=0.0)
        session.wait_until(lambda: lit_layout_row(session) == "Spanish", 10, "the burst to end on the fourth layout")
    finally:
        session.key_up("Super_L", settle=0.5)
    session.wait_until(
        lambda: not layout_differs(session, spanish), 10, "the fourth layout to stay when Super is let go"
    )
    session.log_report().assert_clean()


# ---- the saved layout --------------------------------------------------------------------------------------------------------

BELL_FIRST = (
    "[desktop]\n\n[desktop.layout]\n"
    'top-left = ["search"]\ntop-center = ["clock"]\ntop-right = ["notifications", "controls"]\ndock = []\nsidebar = []\n'
)


def tooltip_says(session: Session, control: str, phrase: str) -> None:
    """Rests the pointer on `control`'s default place and waits for the tooltip that appears under it to say `phrase`."""
    before = idle(session)
    x, y = centre(session, control)
    session.move(x, y)
    wait_for_tooltip(session, before, control)
    find_on_screen(session, phrase, below_bar(session))
    session.move(width_of(session) // 2, session.size[3] // 2)
    time.sleep(0.6)


def test_a_saved_layout_orders_the_right_zone_and_leaves_out_what_it_does_not_name(start):
    """`StatusBar.qml:58-61`, `shell.qml:866-875`: the right zone follows `desktop.layout["top-right"]`. With the bell named before
    the Control Centre cluster, the cluster is at the right edge (the bell's default place says "Control centre" in its tooltip,
    where the default bar says "Notifications"), and the readout, which the layout does not name, is not drawn."""
    default = start("-default")
    quiet = idle(default)
    assert quiet.distinct_colours(control_box(default, "metrics", 10)) > 3, "the default bar draws the readout"
    tooltip_says(default, "bell", "Notifications")
    saved = start("-saved", files={".config/bingux/bingux.toml": BELL_FIRST})
    shot = idle(saved)
    saved.screenshot("saved-layout")
    assert shot.distinct_colours(control_box(saved, "metrics", 10)) <= 3, "the readout is not named, so it is not drawn"
    tooltip_says(saved, "bell", "Control centre")
    saved.log_report().assert_clean()


def test_a_change_of_the_saved_layout_while_the_bar_runs_is_followed(start):
    """`BinguxPreferences.qml:259-266`: the bar re-lays out when `bingux.toml` changes under it, with no restart. The readout is
    drawn at first; after the layout is written without it, it is gone."""
    session = start("-live")
    assert idle(session).distinct_colours(control_box(session, "metrics", 10)) > 3, "the readout is drawn"
    path = session.root / "home" / ".config" / "bingux" / "bingux.toml"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(BELL_FIRST)

    def gone():
        return idle(session).distinct_colours(control_box(session, "metrics", 10)) <= 3

    session.wait_until(gone, 20, "the bar to follow the layout written under it", interval=0.5)
    session.screenshot("followed-layout")
    session.log_report().assert_clean()


CUSTOM = (
    "[desktop]\n\n[desktop.layout]\n"
    'top-left = ["search", "spacer:1", "label:1"]\ntop-center = ["clock"]\n'
    'top-right = ["notifications", "controls"]\ndock = []\nsidebar = []\n\n'
    '[desktop.widget_options."label:1"]\nlabel = "Hello bar"\n'
)


def test_a_custom_layout_draws_a_spacer_and_a_label_in_the_left_zone_and_keeps_the_clock_centred(start):
    session = start("-custom", files={".config/bingux/bingux.toml": CUSTOM})
    shot = idle(session)
    session.screenshot("custom-layout")
    # Search (48 px), a 20 px spacer, then the label starting 6 px in: ink from x 74 on, none in the spacer.
    assert shot.is_blank((50, 8, 66, 24)), "the spacer is empty"
    assert shot.distinct_colours((74, 8, 150, 24)) > 3, "the label is drawn"
    assert shot.distinct_colours(control_box(session, "clock", 20)) > 3, "the clock stays in the middle"
    session.log_report().assert_clean()


WORKSPACES = (
    "[desktop]\n\n[desktop.layout]\n"
    'top-left = ["search"]\ntop-center = ["clock"]\ntop-right = ["workspaces", "controls", "notifications"]\n'
    "dock = []\nsidebar = []\n"
)


def test_the_workspace_button_names_the_active_workspace_and_lists_the_workspaces(start):
    """`WorkspaceWidget.qml`: the grid icon and "N · Name" of the active workspace in a button left of the Control Centre cluster;
    a press opens the list of workspaces under it, and Escape closes it."""
    session = start("-workspaces", files={".config/bingux/bingux.toml": WORKSPACES})
    shot = idle(session)
    session.screenshot("workspace-button")
    # The cluster is 112 px wide at 52 px from the right edge, the bell 48: the button ends 2 px left of them.
    right = width_of(session) - (48 + 2 + 112 + 2)
    assert shot.distinct_colours((right - 60, 8, right - 4, 24)) > 3, "the workspace button draws its label"
    before = idle(session)
    session.click(right - 40, BAR_HEIGHT // 2)
    shown = popup_shot(session, before)
    session.screenshot("workspace-list")
    assert shown.changed_fraction(before, below_bar(session)) > 0.002, "the list is under the bar"
    session.key("Escape")
    gone(session, before)
    session.log_report().assert_clean()


DISPLAY = (
    "[desktop]\n\n[desktop.layout]\n"
    'top-left = ["search"]\ntop-center = ["clock"]\ntop-right = ["controls", "notifications"]\n'
    'dock = []\nsidebar = []\n\n[desktop.widget_options.controls]\ndisplay = "text"\n'
)


def test_a_display_mode_replaces_a_controls_native_look_with_its_text(start):
    """`DesktopLayout.presentation`: `display = "text"` shows "Control centre" in the cluster's place, so the pill is wider than
    the native 112 px and the bell moves with it."""
    session = start("-display", files={".config/bingux/bingux.toml": DISPLAY})
    shot = idle(session)
    session.screenshot("display-text")
    bell_left = width_of(session) - 48
    assert shot.distinct_colours((bell_left - 140, 8, bell_left - 10, 24)) > 3, "the label is drawn left of the bell"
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

# Fractions of the card's pixels (differing by more than 8 in a channel): what the checks below ask at least, each under half of
# what was measured on software and gles (see the comments at the checks).
DAY_CHANGED = 0.0005
MONTH_CHANGED = 0.007


def calendar_box(session: Session) -> tuple[int, int, int, int]:
    """The calendar card: 384 px wide under the middle of the bar, the whole height below the bar."""
    middle = width_of(session) // 2
    return (middle - 192, BAR_HEIGHT + 2, middle + 192, session.size[3])


def test_the_calendar_keys_move_the_day_and_the_month_and_escape_closes_it(start):
    session = start()
    before, opened = open_popup(session, "clock", "popup-calendar")
    card = calendar_box(session)
    session.key("Right")
    moved = session.settled(card, quiet=0.6)
    session.screenshot("popup-calendar-next-day")
    # The QML marks no cell for a day chosen by the keys (the ring is for the Tab key): the heading under the grid names the day
    # and the Today button lights, which is all that changes. Measured on gles: 0.0016 of the card's pixels differ.
    assert moved.changed_fraction(opened, card) > DAY_CHANGED, "the arrow moved the selected day"
    # Page Down is the next month: the grid slides sideways and the new month's days are drawn. Measured on software and gles:
    # the settled month differs from the one before in 0.0149 to 0.0157 of the card's pixels. The slide itself, frame by frame,
    # is held to `shell/plugins/top-bar/tests/calendar_motion.rs`: a picture of a session cannot be timed to fall inside 240 ms.
    session.key("Next")
    settled = session.settled(card, quiet=0.6)
    session.screenshot("popup-calendar-next-month")
    assert settled.changed_fraction(moved, card) > MONTH_CHANGED, "the month changed"
    session.key("Escape")
    gone(session, before)
    session.log_report().assert_clean()
