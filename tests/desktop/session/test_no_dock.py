"""A session with no dock plugin lays out as the QML with `desktop.dock` off (design/surfaces/dock.md, "The dock's top edge").

The dock plugin is not loaded, so nothing answers `bingux.dock.edge` and the readers take `Edge::absent`: the OSD and the cards as
for the settled dock's edge of 96, and search with nothing kept clear of, because the QML's dock is not visible
(`shell.qml:209,334,541,574`, `shell.qml:1324`). The session runs the OSD, search, the control centre and the notification centre on
a short output, where the room the dock leaves a card is what limits it, and measures each in pixels against the QML's numbers.
"""

from __future__ import annotations

import pytest
from bxdesktop import Session
from bxdesktop.kdl import SessionConfig, native_plugin
from test_dock_edge import (
    BAR,
    MODE,
    control_centre_foot,
    history_height,
    history_list,
    notify,
    osd_bottom,
    plugin_state,
    search_formula,
    search_top,
    wait_serving,
)

pytestmark = pytest.mark.needs_gnoblin

CONSUMERS = (
    ("osd", "bingux-shell-osd"),
    ("search", "bingux-shell-search"),
    ("control-centre", "bingux-shell-control-centre"),
    ("bingux-notifications", "bingux-shell-notifications"),
)


@pytest.fixture
def session(request, plugin_stack, artifact_root):
    plugins = []
    for name, library in CONSUMERS:
        binary = plugin_stack.shell_plugin(library)
        if binary is None:
            pytest.skip(
                f"{library} is not built: `cargo build --manifest-path shell/Cargo.toml` and set BINGUX_SHELL_TARGET"
            )
        settings = {"bar_height": BAR} if name == "search" else {}
        plugins.append(native_plugin(name, binary, **settings))
    config = SessionConfig(renderer=request.config.getoption("--renderer"), plugins=tuple(plugins))
    label = f"no-dock-{request.node.name}"
    running = Session(
        plugin_stack,
        artifact_root / label,
        name=label,
        gpu=request.config.getoption("--gpu"),
        desktop="plugins",
        config=config,
        services=(),
        env={"BINGUX_REDUCED_MOTION": "1"},
    )
    running.start()
    for name, _ in CONSUMERS:
        running.wait_until(lambda name=name: plugin_state(running, name) == "running", 30, f"{name} to run")
    output = running._objects("output")[0]["id"]
    running.gnoblinctl("output", "call", str(output), "apply", f"mode={MODE}@60.000", "scale=1")
    running.wait_until(lambda: running._layout()[3] == 600, 30, "the output to take its mode")
    running.relayout()
    yield running
    running.stop()
    assert not running.leftover, f"processes left in the session's PID namespace: {running.leftover}"


def test_a_session_with_no_dock_lays_out_as_the_qml_with_the_dock_off(session):
    _, _, width, height = session.size
    assert height == 600, session.size
    wait_serving(session)
    assert all(row["name"] != "dock" for row in session._gnoblin_json("plugin", "list")), "no dock plugin runs here"
    # One notification for each of 40 applications: a group of one is a row, so the history's list is tall enough to stop at the room.
    for index in range(40):
        notify(session, f"Note {index}", f"App{index}")
    toasts = (width - 440, 0, width, height - 110)
    session.wait_until(lambda: not session.capture().is_blank(toasts, spread=3), 30, "the toasts to show", interval=0.5)
    session.wait_until(lambda: session.capture().is_blank(toasts, spread=3), 60, "the toasts to go", interval=1.0)
    blank = session.settled().pixels.copy()
    # The OSD: `dockTopFromBottom` 96 + the dock's padding 8 + 16 (`shell.qml:334`), as the default dock puts it.
    assert abs(osd_bottom(session, blank) - (height - 120)) <= 2
    # Search: the dock is not visible, so `dockSafeInset` is 0 (`shell.qml:209`).
    assert abs(search_top(session, blank) - search_formula(height, 0)) <= 2
    # The control centre keeps `max(104, 96)` (`shell.qml:541`), as it does for the default dock.
    assert abs(control_centre_foot(session, blank) - (height - 104 - 8)) <= 2
    # The notification centre's list stops at the same room (`shell.qml:574`).
    listed = history_height(session, blank)
    assert listed > 0
    assert history_list(height, 104) < 0.8 * height - 40, "the short output makes the dock's room what limits the list"
    session.screenshot("no-dock")
    session.log_report().assert_clean()
