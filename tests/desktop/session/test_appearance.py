"""A surface follows the desktop's colour scheme and accent while it runs (shell host, `follow`).

The `hello` plugin draws a bar with bingux-ui: its background is the window's colour and a swatch next to the menu button is the
accent. Each test starts its own Gnoblin with that plugin and changes the GNOME interface settings in the session with
`gsettings`, as GNOME Settings does, and reads the bar from screenshots. Nothing restarts: the plugin watches
`org.gnome.desktop.interface` itself, as the QML shell's `Theme.qml` does.

A `BINGUX_COLOR_SCHEME` or `BINGUX_ACCENT` pin in the plugin's environment wins over the settings, as it does for every window.
"""

from __future__ import annotations

import time

import pytest
from bxdesktop import Session
from bxdesktop.kdl import Block, SessionConfig, program_plugin

pytestmark = pytest.mark.needs_gnoblin

BAR_HEIGHT = 32
# Empty bar, well clear of the button and the swatch.
BAR_FREE = (400, 4, 600, BAR_HEIGHT - 4)
# The swatch: 24 px square, 4 px from the bar's top, after the button's 110 px and the gaps.
SWATCH = (124, 8, 132, 24)
# The menu that opens below the button, with the plugin's eight rows.
MENU = (40, 60, 200, 300)
INTERFACE = "org.gnome.desktop.interface"


@pytest.fixture
def start(request, plugin_stack, artifact_root):
    """A function that starts a session with the `hello` plugin; every session it made is stopped afterwards."""
    hello = plugin_stack.shell_binary("bingux-shell-hello")
    if hello is None:
        pytest.skip(
            "bingux-shell-hello is not built: `cargo build --manifest-path shell/Cargo.toml` and set BINGUX_SHELL_TARGET"
        )
    sessions: list[Session] = []

    def start(env: dict[str, str] | None = None) -> Session:
        config = SessionConfig(
            renderer=request.config.getoption("--renderer"),
            plugins=(Block("safe-areas", switch=True), program_plugin("hello", hello)),
        )
        label = f"appearance-{request.node.name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            env=env or {},
        )
        sessions.append(session)
        session.start()
        # A bar that is not on the screen yet cannot be clicked, and the enter that a surface should hear when it appears
        # under the pointer does not arrive (`test_late_bar.py`). The surface of a debug build on a busy machine comes up a
        # second or more after `start` returns: wait for the bar before the first move or click.
        session.wait_until(lambda: bar_drawn(session), 30, "the bar to be drawn")
        return session

    yield start
    for session in sessions:
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


def gsettings(session: Session, key: str, value: str) -> None:
    session.run(["gsettings", "set", INTERFACE, key, value])


def brightness(colour) -> float:
    red, green, blue = (float(channel) for channel in colour[:3])
    return 0.299 * red + 0.587 * green + 0.114 * blue


def bar_drawn(session: Session) -> bool:
    """Whether the plugin's bar is on the screen: the output is black until it is drawn, and the bar is not black."""
    return brightness(session.capture().mean_colour(BAR_FREE)) > 8


def bar_is(session: Session, light: bool):
    """Whether the bar's free part is light (or dark): the page background of the window's scheme. An undrawn bar is neither."""
    level = brightness(session.capture().mean_colour(BAR_FREE))
    return level > 8 and (level > 128) == light


def hue_of(session: Session) -> str:
    """The channel the swatch is most made of."""
    red, green, blue = session.capture().mean_colour(SWATCH)[:3]
    return ("red", "green", "blue")[max(range(3), key=lambda channel: (red, green, blue)[channel])]


def test_the_bar_follows_the_colour_scheme_both_ways_with_no_restart(start):
    session = start()
    gsettings(session, "color-scheme", "'prefer-dark'")
    session.wait_until(lambda: bar_is(session, light=False), 30, "the bar to be dark")
    dark = session.screenshot("dark")
    gsettings(session, "color-scheme", "'prefer-light'")
    session.wait_until(lambda: bar_is(session, light=True), 30, "the bar to turn light")
    light = session.screenshot("light")
    assert brightness(light.mean_colour(BAR_FREE)) - brightness(dark.mean_colour(BAR_FREE)) > 80
    gsettings(session, "color-scheme", "'prefer-dark'")
    session.wait_until(lambda: bar_is(session, light=False), 30, "the bar to turn dark again")
    session.log_report().assert_clean()


def test_the_swatch_follows_the_accent(start):
    session = start()
    gsettings(session, "accent-color", "'red'")
    session.wait_until(lambda: hue_of(session) == "red", 30, "the swatch to turn red")
    before = session.screenshot("red").mean_colour(SWATCH)
    gsettings(session, "accent-color", "'green'")
    session.wait_until(lambda: hue_of(session) == "green", 30, "the swatch to turn green")
    after = session.screenshot("green").mean_colour(SWATCH)
    assert before != after
    gsettings(session, "accent-color", "'blue'")
    session.wait_until(lambda: hue_of(session) == "blue", 30, "the swatch to turn blue")
    session.log_report().assert_clean()


def test_the_open_menu_follows_too(start):
    session = start()
    gsettings(session, "color-scheme", "'prefer-dark'")
    session.wait_until(lambda: bar_is(session, light=False), 30, "the bar to be dark")
    closed = session.settled(MENU)
    session.click(48, 16)
    session.wait_until(
        lambda: closed.changed_fraction(session.capture(), MENU, tolerance=1) > 0.1, 30, "the menu to open"
    )
    dark = brightness(session.capture().mean_colour(MENU))
    session.screenshot("menu-dark")
    gsettings(session, "color-scheme", "'prefer-light'")
    try:
        session.wait_until(
            lambda: brightness(session.capture().mean_colour(MENU)) > dark + 40, 30, "the open menu to turn light"
        )
    finally:
        session.screenshot("menu-light")
    session.log_report().assert_clean()


def test_a_pin_in_the_environment_wins_over_the_settings(start):
    session = start({"BINGUX_COLOR_SCHEME": "dark", "BINGUX_ACCENT": "teal"})
    gsettings(session, "color-scheme", "'prefer-light'")
    gsettings(session, "accent-color", "'red'")
    # Give the plugin the time it takes the other tests to follow; then it must still be dark and teal.
    session.wait_until(lambda: bar_is(session, light=False), 30, "the bar to be dark")
    time.sleep(3)
    session.screenshot("pinned")
    assert bar_is(session, light=False), "the pinned scheme holds"
    assert hue_of(session) != "red", "the pinned accent holds"
    session.log_report().assert_clean()
