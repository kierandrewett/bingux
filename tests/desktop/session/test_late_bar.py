"""A surface that appears under a pointer that is already there takes input.

A session starts with no shell plugin and the pointer is put where the `hello` plugin's menu button will be. The plugin is
then switched on, as it is when a shell plugin starts at login or starts again after a reload, and its bar is drawn under
the pointer. The pointer moves a little and clicks, and the menu opens: the node hears the motion, the press and the
release. What it does not hear is an enter: Gnoblin does not send one to a node that appeared under a still pointer, so
nothing may wait for one.
"""

from __future__ import annotations

import pytest
from bxdesktop import Session
from bxdesktop.kdl import Block, SessionConfig, native_plugin

pytestmark = pytest.mark.needs_gnoblin

BUTTON = (48, 16)
# The part of the bar clear of the button; the output is black until the bar is drawn.
BAR_FREE = (400, 4, 600, 28)
# The menu that opens below the button.
MENU = (40, 60, 200, 300)


def drawn(session: Session) -> bool:
    red, green, blue = (float(channel) for channel in session.capture().mean_colour(BAR_FREE)[:3])
    return 0.299 * red + 0.587 * green + 0.114 * blue > 8


def test_a_bar_that_appears_under_the_pointer_takes_the_click(request, plugin_stack, artifact_root):
    hello = plugin_stack.shell_plugin("bingux-shell-hello")
    if hello is None:
        pytest.skip("bingux-shell-hello is not built: `cargo build --manifest-path shell/Cargo.toml`")
    renderer = request.config.getoption("--renderer")
    without = SessionConfig(renderer=renderer, plugins=(Block("safe-areas", switch=True),))
    with_bar = SessionConfig(
        renderer=renderer, plugins=(Block("safe-areas", switch=True), native_plugin("hello", hello))
    )
    session = Session(
        plugin_stack,
        artifact_root / "late-bar",
        name="late-bar",
        gpu=request.config.getoption("--gpu"),
        desktop="plugins",
        config=without,
        services=(),
    )
    try:
        session.start()
        session.move(*BUTTON)
        closed = session.settled(MENU)
        assert not drawn(session), "no bar yet"
        (session.root / "home" / ".config" / "gnoblin" / "config.kdl").write_text(session.config_text(with_bar))
        session.run(["gnoblinctl", "config", "reload"])
        session.wait_until(lambda: drawn(session), 30, "the bar to be drawn under the pointer")
        for step in range(3):
            session.move(BUTTON[0] + 1 + step % 2, BUTTON[1])
        session.click(*BUTTON)
        session.wait_until(
            lambda: closed.changed_fraction(session.capture(), MENU, tolerance=1) > 0.1, 30, "the menu to open"
        )
        session.log_report().assert_clean()
    finally:
        session.stop()
