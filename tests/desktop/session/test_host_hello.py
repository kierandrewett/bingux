"""Tier 3 of the shell host (design/shell.md, "Testing"): the `hello` plugin in a real Gnoblin session.

The plugin shows a bar along the top of the output with one bingux-ui menu button; the menu opens below it as a popup of the
host. The test starts Gnoblin on its headless backend with `hello`, `safe-areas` and the bundled `blur` plugin, and drives it
as a person would: it moves the virtual pointer, clicks, and types Escape, and it reads the result from screenshots.

The contract tests (`shell/host/tests/contract.rs`) say what the host writes to the tree; this says what the compositor
does with it. The colours are the theme's, so the checks compare screenshots with each other and not with fixed colours.
"""

import time

import pytest
from bxdesktop import Session
from bxdesktop.kdl import Block, SessionConfig, native_plugin, shipped_switches

pytestmark = pytest.mark.needs_gnoblin

BAR_HEIGHT = 32
# The menu button, and the menu that opens below it with the plugin's default eight rows, in the output's logical pixels.
BUTTON_BOX = (0, 0, 110, BAR_HEIGHT)
BUTTON_CENTRE = (48, 16)
MENU_BOX = (12, 46, 216, 342)
# Where the first row of the menu is.
FIRST_ROW = (60, 64)


def near(colour, expected, tolerance=8):
    return all(abs(a - b) <= tolerance for a, b in zip(colour, expected, strict=True))


def test_gnoblin_runs_the_plugin(plugin_desktop):
    def hello_state():
        rows = plugin_desktop._gnoblin_json("plugin", "list")
        return next((row for row in rows if row["name"] == "hello"), {}).get("state")

    plugin_desktop.wait_until(lambda: hello_state() == "running", 30, "the hello plugin to be running")
    state = hello_state()
    assert state == "running", f"hello is {state}:\n{plugin_desktop.tail('gnoblin.log')}"


def test_a_session_of_plugins_starts_with_the_installed_sessions_bundled_plugins_off(plugin_desktop):
    """The bundled plugins `gnoblin/bingux.kdl` switches off (a Bingux surface replaces each) are off in every session of plugins, so a
    test never runs one the real session does not."""
    rows = {row["name"]: row for row in plugin_desktop._gnoblin_json("plugin", "list")}
    switched = [block.name for block in shipped_switches()]
    assert switched, "the shipped file switches some bundled plugins off"
    for name in switched:
        assert rows.get(name, {}).get("state") == "disabled", f"{name}: {rows.get(name)}"


def spread(region):
    """The largest difference between the lightest and the darkest pixel of a region, per channel."""
    pixels = region.reshape(-1, 3)
    return int((pixels.max(axis=0).astype(int) - pixels.min(axis=0).astype(int)).max())


def test_the_bar_is_drawn_along_the_top_of_the_output(plugin_desktop):
    desktop = plugin_desktop
    left, top, width, height = desktop.size
    middle = ((left + width) // 2, top + 2, (left + width) // 2 + 200, top + BAR_HEIGHT - 2)
    below = (middle[0], top + BAR_HEIGHT + 8, middle[2], top + BAR_HEIGHT + 60)
    desktop.wait_until(lambda: spread(desktop.capture().region(BUTTON_BOX)) > 20, 20, "the button to be drawn")
    shot = desktop.screenshot("bar")
    assert shot.size == (width, height)
    assert spread(shot.region(middle)) <= 4, "the bar is one flat colour across the output"
    assert not near(shot.mean_colour(middle), shot.mean_colour(below), 4), "and ends where it says it does"
    assert spread(shot.region(BUTTON_BOX)) > 20, "the button and its label are drawn on it"


def test_the_pointer_lights_the_button_and_leaves_it(plugin_desktop):
    desktop = plugin_desktop
    desktop.move(400, 300)
    idle = desktop.settled(BUTTON_BOX)
    desktop.move(*BUTTON_CENTRE)
    lit = desktop.settled(BUTTON_BOX)
    assert idle.changed_fraction(lit, BUTTON_BOX, tolerance=3) > 0.2, "the button's fill changes under the pointer"
    desktop.move(400, 300)
    assert desktop.settled(BUTTON_BOX).changed_fraction(idle, BUTTON_BOX, tolerance=3) < 0.02, "and goes back"


def test_a_window_keeps_clear_of_the_room_the_bar_reserves(plugin_desktop):
    desktop = plugin_desktop
    client = desktop.launch(["foot", "sleep", "600"], title="foot")
    try:
        # The window is first placed at the origin and then by `safe-areas`, which keeps it inside what the bar leaves.
        desktop.wait_until(
            lambda: desktop.windows() and min(window["y"] for window in desktop.windows()) >= BAR_HEIGHT,
            10,
            f"safe-areas to place the window below the {BAR_HEIGHT} px the bar reserves",
        )
    finally:
        client.close()
        desktop.wait_until(lambda: not desktop.windows(), 10, "the window to close")


def test_clicking_the_button_opens_the_menu_and_escape_closes_it(plugin_desktop):
    desktop = plugin_desktop
    desktop.move(400, 300)
    before = desktop.settled(MENU_BOX)

    desktop.click(*BUTTON_CENTRE)
    opened = desktop.settled(MENU_BOX)
    desktop.screenshot("menu-open")
    assert opened.changed_fraction(before, MENU_BOX) > 0.5, "the card covers its rectangle"
    assert opened.changed_fraction(before, (500, 400, 900, 700)) < 0.01, "and not what is far from it"

    desktop.key("Escape")
    closed = desktop.settled(MENU_BOX)
    desktop.screenshot("menu-closed")
    assert closed.changed_fraction(before, MENU_BOX) < 0.01, "Escape closes it: the output looks as before"


def test_clicking_outside_closes_the_menu_without_clicking_through(plugin_desktop):
    desktop = plugin_desktop
    desktop.move(400, 300)
    before = desktop.settled(MENU_BOX)
    desktop.click(*BUTTON_CENTRE)
    assert desktop.settled(MENU_BOX).changed_fraction(before, MENU_BOX) > 0.5

    desktop.click(900, 400)
    assert desktop.settled(MENU_BOX).changed_fraction(before, MENU_BOX) < 0.01


def test_choosing_a_menu_item_closes_the_menu(plugin_desktop):
    desktop = plugin_desktop
    desktop.move(400, 300)
    before = desktop.settled(MENU_BOX)
    desktop.click(*BUTTON_CENTRE)
    assert desktop.settled(MENU_BOX).changed_fraction(before, MENU_BOX) > 0.5
    desktop.click(*FIRST_ROW)
    assert desktop.settled(MENU_BOX).changed_fraction(before, MENU_BOX) < 0.01


def test_the_arrow_keys_home_end_and_enter_work_in_the_menu(plugin_desktop):
    desktop = plugin_desktop
    desktop.move(400, 300)
    before = desktop.settled(MENU_BOX)
    desktop.click(*BUTTON_CENTRE)
    idle = desktop.settled(MENU_BOX)
    assert idle.changed_fraction(before, MENU_BOX) > 0.5

    desktop.key("Down")
    first = desktop.settled(MENU_BOX)
    desktop.screenshot("menu-keyboard-down")
    assert first.changed_fraction(idle, MENU_BOX, tolerance=3) > 0.002, "Down highlights the first row"
    desktop.key("Down")
    second = desktop.settled(MENU_BOX)
    assert second.changed_fraction(first, MENU_BOX, tolerance=3) > 0.002, (
        "Down again moves the highlight to the next row"
    )
    desktop.key("End")
    last = desktop.settled(MENU_BOX)
    assert last.changed_fraction(second, MENU_BOX, tolerance=3) > 0.002, "End goes to the last row"
    desktop.key("Home")
    assert desktop.settled(MENU_BOX).changed_fraction(first, MENU_BOX, tolerance=3) < 0.002, (
        "Home goes back to the first row"
    )
    desktop.key("Up")
    wrapped = desktop.settled(MENU_BOX)
    assert wrapped.changed_fraction(first, MENU_BOX, tolerance=3) > 0.002, "Up from the first row leaves it"
    desktop.key("Escape")
    assert desktop.settled(MENU_BOX).changed_fraction(before, MENU_BOX) < 0.01, "Escape closes the menu"


def test_enter_chooses_the_highlighted_row_and_closes_the_menu(plugin_desktop):
    desktop = plugin_desktop
    desktop.move(400, 300)
    before = desktop.settled(MENU_BOX)
    desktop.click(*BUTTON_CENTRE)
    assert desktop.settled(MENU_BOX).changed_fraction(before, MENU_BOX) > 0.5
    desktop.key("Down")
    desktop.key("Return")
    assert desktop.settled(MENU_BOX).changed_fraction(before, MENU_BOX) < 0.01, (
        "Enter chooses the row and the menu closes"
    )


def test_the_session_logged_no_error_about_the_plugin(plugin_desktop):
    plugin_desktop.log_report().assert_clean()
    log = plugin_desktop.tail("gnoblin.log", 100000)
    assert "event handler panicked" not in log, "a handler of the bingux-ui tree panicked (the guard caught it)"
    assert "[ui-blocking]" not in log, "bingux-ui blocked the plugin's thread"


@pytest.fixture
def own_desktop(request, plugin_stack, artifact_root, host_before):
    """A session of its own, for the tests that make the plugin panic, so the shared session's log stays clean."""
    hello = plugin_stack.shell_plugin("bingux-shell-hello")
    if hello is None:
        pytest.skip("bingux-shell-hello is not built")
    config = SessionConfig(
        renderer=request.config.getoption("--renderer"),
        plugins=(Block("safe-areas", switch=True), native_plugin("hello", hello)),
    )
    session = Session(
        plugin_stack,
        artifact_root / "plugins-panic",
        name="plugins-panic",
        gpu=request.config.getoption("--gpu"),
        desktop="plugins",
        config=config,
        services=(),
    )
    session.start()
    yield session
    session.stop()
    session.assert_ended()


def hello_state(desktop):
    rows = desktop._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == "hello"), {}).get("state")


def test_a_panic_in_a_callback_and_in_the_middle_of_a_turn_is_contained(own_desktop):
    """Gnoblin catches a Rust panic of a plugin callback and delivers the next event; the host's turn is such a callback, so a panic
    in a render leaves the shell working: the plugin keeps running, the compositor stays up, and the bar and its menu still work."""
    desktop = own_desktop
    desktop.wait_until(lambda: hello_state(desktop) == "running", 30, "hello to run")
    desktop.wait_until(lambda: spread(desktop.capture().region(BUTTON_BOX)) > 20, 20, "the button to be drawn")
    desktop.gnoblinctl("plugin", "call", "hello::panic", check=False)
    assert hello_state(desktop) == "running", "a panic in an export's callback does not stop the plugin"
    desktop.gnoblinctl("plugin", "call", "hello::panic-in-render")
    desktop.move(400, 300)
    idle = desktop.settled(BUTTON_BOX)
    desktop.move(*BUTTON_CENTRE)  # the hover asks for a frame, and its render panics
    time.sleep(1.0)
    log = desktop.tail("gnoblin.log", 100000)
    assert "asked for by hello::panic-in-render" in log, "the panic was logged"
    assert "asked for by hello::panic" in log
    assert hello_state(desktop) == "running", "a panic in the middle of a turn does not stop the plugin"
    assert desktop.alive
    desktop.move(400, 300)
    desktop.move(*BUTTON_CENTRE)
    lit = desktop.settled(BUTTON_BOX)
    assert lit.changed_fraction(idle, BUTTON_BOX, tolerance=3) > 0.002, (
        "the next frames are drawn: the pointer lights the button"
    )
    before = desktop.settled(MENU_BOX)
    desktop.click(*BUTTON_CENTRE)
    assert desktop.settled(MENU_BOX).changed_fraction(before, MENU_BOX) > 0.5, "and the menu still opens"
    desktop.key("Escape")
