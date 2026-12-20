"""Tier 3 of the shell host (design/shell.md, "Testing"): the `hello` plugin in a real Gnoblin session.

The plugin shows a bar along the top of the output with one button; the button opens a 400x600 popup below it. The test
starts Gnoblin on its headless backend with `hello`, `safe-areas` and the bundled `blur` plugin, and drives it as a person
would: it moves the virtual pointer, clicks, and types Escape, and it reads the result from screenshots.

The contract tests (`shell/host/tests/contract.rs`) say what the host writes to the tree; this says what the compositor
does with it.
"""

import pytest

pytestmark = pytest.mark.needs_gnoblin

BAR_HEIGHT = 32
# The colours of the plugin (shell/plugins/hello/src/main.rs).
BAR = (28, 28, 32)
BUTTON = (70, 120, 200)
BUTTON_HOVER = (100, 150, 230)
# The button, and the popup that opens 6 px below it, in the output's logical pixels.
BUTTON_BOX = (8, 4, 104, 28)
POPUP_BOX = (8, 34, 408, 634)


def near(colour, expected, tolerance=8):
    return all(abs(a - b) <= tolerance for a, b in zip(colour, expected, strict=True))


def test_gnoblin_runs_the_plugin(plugin_desktop):
    def hello_state():
        rows = plugin_desktop._gnoblin_json("plugin", "list")
        return next((row for row in rows if row["name"] == "hello"), {}).get("state")

    state = plugin_desktop.wait_until(hello_state, 20, "the hello plugin to be listed")
    assert state == "running", f"hello is {state}:\n{plugin_desktop.tail('gnoblin.log')}"


def test_the_bar_is_drawn_along_the_top_of_the_output(plugin_desktop):
    desktop = plugin_desktop
    left, top, width, height = desktop.size
    middle = ((left + width) // 2, top + 2, (left + width) // 2 + 200, top + BAR_HEIGHT - 2)
    desktop.wait_until(lambda: near(desktop.capture().mean_colour(middle), BAR), 20, "the bar to be drawn")
    shot = desktop.screenshot("bar")
    assert shot.size == (width, height)
    assert near(shot.mean_colour(middle), BAR), shot.mean_colour(middle)
    assert near(shot.mean_colour((12, 8, 100, 24)), BUTTON), shot.mean_colour((12, 8, 100, 24))
    below = (middle[0], top + BAR_HEIGHT + 8, middle[2], top + BAR_HEIGHT + 60)
    assert not near(shot.mean_colour(below), BAR), "the bar ends where it says it does"


def test_the_pointer_lights_the_button_and_leaves_it(plugin_desktop):
    desktop = plugin_desktop
    desktop.move(400, 300)
    idle = desktop.settled(BUTTON_BOX)
    desktop.move(56, 16)
    lit = desktop.settled(BUTTON_BOX)
    assert near(lit.mean_colour((12, 8, 100, 24)), BUTTON_HOVER), lit.mean_colour((12, 8, 100, 24))
    assert idle.changed_fraction(lit, BUTTON_BOX) > 0.5
    desktop.move(400, 300)
    assert near(desktop.settled(BUTTON_BOX).mean_colour((12, 8, 100, 24)), BUTTON)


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


def test_clicking_the_button_opens_the_popup_and_escape_closes_it(plugin_desktop):
    desktop = plugin_desktop
    desktop.move(400, 300)
    before = desktop.settled(POPUP_BOX)

    desktop.click(56, 16)
    opened = desktop.settled(POPUP_BOX)
    desktop.screenshot("popup-open")
    assert opened.changed_fraction(before, POPUP_BOX) > 0.5, "the popup card covers its rectangle"
    assert opened.changed_fraction(before, (500, 700, 900, 710)) < 0.01, "and not what is far from it"

    desktop.key("Escape")
    closed = desktop.settled(POPUP_BOX)
    desktop.screenshot("popup-closed")
    assert closed.changed_fraction(before, POPUP_BOX) < 0.01, "Escape closes it: the output looks as before"


def test_clicking_outside_closes_the_popup_without_clicking_through(plugin_desktop):
    desktop = plugin_desktop
    desktop.move(400, 300)
    before = desktop.settled(POPUP_BOX)
    desktop.click(56, 16)
    assert desktop.settled(POPUP_BOX).changed_fraction(before, POPUP_BOX) > 0.5

    desktop.click(900, 400)
    assert desktop.settled(POPUP_BOX).changed_fraction(before, POPUP_BOX) < 0.01


def test_the_popup_row_that_says_close_closes_it(plugin_desktop):
    desktop = plugin_desktop
    desktop.move(400, 300)
    before = desktop.settled(POPUP_BOX)
    desktop.click(56, 16)
    assert desktop.settled(POPUP_BOX).changed_fraction(before, POPUP_BOX) > 0.5
    # Rows are 40 px tall at 8 px gaps inside the card; the third is the one that closes it.
    desktop.click(POPUP_BOX[0] + 200, POPUP_BOX[1] + 8 + 2 * 48 + 20)
    assert desktop.settled(POPUP_BOX).changed_fraction(before, POPUP_BOX) < 0.01


def test_the_session_logged_no_error_about_the_plugin(plugin_desktop):
    plugin_desktop.log_report().assert_clean()
