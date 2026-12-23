"""The control centre, the one popup of the QML shell that is not a plugin yet, opens and closes through the shell's public IPC and draws.

An empty panel draws little, so "drew something" means more than a tenth of a percent of the pixels changed.

The other panels this file used to open are proved by their plugins' own files, each in a session of its own plugin:

| Panel (QML IPC)  | Plugin test                                                                                                              |
| ---------------- | ------------------------------------------------------------------------------------------------------------------------ |
| `search`         | `test_search.py`: `test_a_tap_of_super_opens_the_card_above_the_middle_and_a_second_closes_it` (the card is drawn, its box is read from the screenshot), `test_escape_and_a_press_outside_close_the_card` |
| `calendar`       | `test_top_bar.py`: `test_a_click_opens_the_popup_and_the_same_control_closes_it[clock]`, `test_the_calendar_keys_move_the_day_and_the_month_and_escape_closes_it` |
| `notifications`  | `test_notifications.py`: `test_the_bars_request_event_opens_closes_and_toggles_the_history`, `test_the_history_lists_the_cards_scrolls_and_clears`, `test_the_history_draws_no_panel_of_its_own_over_the_desktop` |
| unknown panel    | not portable: the QML's `shell panel NAME open` command table answered "Unknown panel". A plugin panel is asked for by a `bingux.panel.request` event that names its own plugin; a name nobody owns is heard by no one, and there is no reply to assert on |

The control centre goes to `test_control_centre.py` (branch `sp/control-centre`: `test_the_card_opens_on_the_bars_request_and_closes_on_the_same`,
`test_the_bars_control_opens_the_card_under_it_and_a_second_press_closes_it`) when that branch merges; this file goes with `shell/bingux`.
"""

import pytest

# needs_quickshell: it opens the QML shell's control centre through its IPC. qml_removal: the control centre is a plugin on
# `sp/control-centre`, whose `test_control_centre.py` replaces this file.
pytestmark = [pytest.mark.needs_gnoblin, pytest.mark.needs_quickshell, pytest.mark.qml_removal]


def is_open(desktop, name: str) -> bool:
    return desktop.shell_json("shell", "panel", name, "status")["open"]


def test_the_control_centre_opens_draws_and_closes(desktop):
    name = "controls"
    closed = desktop.settled()
    assert not is_open(desktop, name)

    assert desktop.shell_json("shell", "panel", name, "open") == {"ok": True, "open": True}
    desktop.wait_until(lambda: is_open(desktop, name), 10, f"{name} to report open")
    opened = desktop.wait_until(
        lambda: (shot := desktop.capture()).changed_fraction(closed) > 0.001 and shot, 15, f"{name} to be drawn"
    )
    desktop.screenshot(f"{name}-open")
    assert opened.changed_fraction(closed) > 0.001

    desktop.shell_ipc("shell", "panel", name, "close")
    desktop.wait_until(lambda: not is_open(desktop, name), 10, f"{name} to close")
    desktop.wait_until(
        lambda: desktop.capture().changed_fraction(closed, tolerance=12) < 0.01, 15, f"{name} to be gone"
    )
