"""`bxdesktop.menu_trace` joins the host's trace lines of one menu into the steps it went through."""

from __future__ import annotations

from bxdesktop import menu_trace

LINES = [
    "shell-input turn=10 mono_us=1000000 node=4 button=Right pressed=true",
    "shell-input turn=11 mono_us=1080000 node=4 button=Right pressed=false",
    "dock-menu step=app-menu-effect mono_us=1112000",
    "dock-menu step=app-menu-root mono_us=1115000",
    "shell-popup-build turn=13 id=2 began_us=1130000 ended_us=1134000 made=true",
    "shell-popup node=9 name=Dock_app_menu size=280x190 id=2 turn=13 mono_us=1136000 asked_us=1116000",
    "shell-write turn=13 mono_us=1141000 node=9 picture=280x190 scale=1",
    "shell-write turn=14 mono_us=1150000 node=9 picture=280x190 scale=1",
    "shell-popup-open turn=13 mono_us=1142000 node=9",
]


def test_the_steps_of_a_menu_come_in_order_after_the_last_pointer_event_before_the_request():
    [opening] = menu_trace.openings(LINES)
    assert opening.name == "Dock_app_menu"
    assert opening.trigger_us == 1080000
    table = opening.table()
    assert list(table) == [
        "press",
        "trigger",
        "dock:app-menu-effect",
        "dock:app-menu-root",
        "asked",
        "build-began",
        "build-ended",
        "node-made",
        "first-picture",
        "motion-started",
    ]
    assert table["dock:app-menu-effect"] == (32.0, None)
    assert table["first-picture"] == (61.0, 13)


def test_a_popup_with_no_pointer_event_before_its_request_is_not_an_opening():
    assert menu_trace.openings(LINES[2:]) == []
