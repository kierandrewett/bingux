"""Keyboard and pointer input reach the clients through Gnoblin, as they would from a real seat.

These run on the plugins desktop (`plugin_idle`): what they prove is the harness's virtual keyboard and pointer and Gnoblin's focus
rules, and none of it depends on a shell. That Super opens search and Escape closes it is `test_search.py`
(`test_a_tap_of_super_opens_the_card_above_the_middle_and_a_second_closes_it`,
`test_escape_and_a_press_outside_close_the_card`): the search plugin reads the Super tap itself, so the plugin's session is where
the accelerator is proved.
"""

import pytest

pytestmark = pytest.mark.needs_gnoblin


def window(desktop, window_id):
    return next(w for w in desktop.windows() if w["id"] == window_id)


def test_typed_text_reaches_the_focused_client(plugin_idle):
    desktop = plugin_idle
    client = desktop.launch(["foot", "sh", "-c", "cat > /tmp/typed.txt"], title="foot")
    desktop.wait_focused(client)
    desktop.type("hello bingux 42")
    desktop.key("Return")
    desktop.key("Control_L", "d")  # end of input: cat exits and the file is complete
    desktop.wait_until(lambda: client.process.poll() is not None, 10, "the client to exit")
    assert desktop.run(["cat", "/tmp/typed.txt"]).stdout == "hello bingux 42\n"


def test_a_click_moves_keyboard_focus_to_the_window_under_the_pointer(plugin_idle):
    desktop = plugin_idle
    # Two windows side by side, so a point inside each is unambiguous.
    desktop.place("input-first", 20, 60, 500, 400)
    desktop.place("input-second", 700, 60, 500, 400)
    first = desktop.launch(["foot", "-a", "input-first", "sleep", "600"], title="foot")
    second = desktop.launch(["foot", "-a", "input-second", "sleep", "601"], title="foot")
    desktop.wait_until(lambda: window(desktop, second.window["id"])["focused"], 10, "the second window to be focused")

    desktop.click(250, 250)  # inside the first window
    desktop.wait_until(lambda: window(desktop, first.window["id"])["focused"], 10, "a click to focus the first window")
    assert not window(desktop, second.window["id"])["focused"]

    desktop.click(900, 250)  # inside the second
    desktop.wait_until(
        lambda: window(desktop, second.window["id"])["focused"], 10, "a click to focus the second window"
    )
    assert not window(desktop, first.window["id"])["focused"]
