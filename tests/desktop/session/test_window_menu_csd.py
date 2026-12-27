"""The window menu of a window that draws its own title bar (GTK 4 and libadwaita: `xdg_toplevel.show_window_menu`, or the GTK shell's
`titlebar_gesture`), in a real Gnoblin session with the `window-tools` plugin.

A right click on such a header bar has to open the menu the first time, and every time after it: on a small GTK 4 client
and on the real Nautilus.

The clicks are a person's: a press, 80 ms, a release, then a wait for the card, and Escape before the next.
"""

from __future__ import annotations

import subprocess
import time
from pathlib import Path

import numpy as np
import pytest
from bxdesktop import Session
from bxdesktop.kdl import Block, SessionConfig, native_plugin, shipped_plugin

pytestmark = pytest.mark.needs_gnoblin

CLIENT = Path(__file__).resolve().parents[1] / "clients" / "gtk_window.py"
EXISTING_USER = {".config/bingux/bingux.toml": "[desktop]\n"}
# The card is 220 px wide and under 300 px high; it opens at the pointer.
CARD = (240, 300)
CLICKS = 20
# A person's press lasts 30 to 200 ms; the clicks take each in turn.
HOLDS = (0.03, 0.08, 0.2)


def plugin_state(session: Session, name: str) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == name), {}).get("state")


@pytest.fixture
def start(request, plugin_stack, artifact_root):
    sessions: list[Session] = []

    def start(alive: int = 1500) -> Session:
        tools = plugin_stack.shell_plugin("bingux-shell-window-tools")
        frames = plugin_stack.shell_plugin("bingux-shell-window-frames")
        if tools is None or frames is None:
            pytest.skip("bingux-shell-window-tools and bingux-shell-window-frames are not built")
        label = f"window-menu-csd-{request.node.name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=SessionConfig(
                renderer=request.config.getoption("--renderer"),
                plugins=(
                    shipped_plugin("bingux-window-frames", frames),
                    Block("window-management", (("check-alive-timeout", alive),)),
                    native_plugin("window-tools", tools),
                ),
            ),
            services=(),
            env={"BINGUX_COLOR_SCHEME": "prefer-dark", "BINGUX_REDUCED_MOTION": "0"},
            home_files=EXISTING_USER,
        )
        sessions.append(session)
        session.start()
        for name in ("bingux-window-frames", "window-tools"):
            session.wait_until(
                lambda name=name: plugin_state(session, name) == "running", 60, f"the {name} plugin to run"
            )
        return session

    yield start
    for session in sessions:
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


def card_drawn(session: Session, before, region: tuple[int, int, int, int]) -> bool:
    """Whether a card is drawn in `region`: a good part of it differs from `before`, which was taken with no card up."""
    left, top, right, bottom = region
    shot = session.capture()
    diff = np.abs(
        shot.pixels[top:bottom, left:right, :3].astype(int) - before.pixels[top:bottom, left:right, :3].astype(int)
    )
    return float((diff.max(axis=-1) > 8).mean()) > 0.3


def window_drawn(session: Session, region: tuple[int, int, int, int]) -> bool:
    """Whether most of `region` is something other than the black behind the windows."""
    left, top, right, bottom = region
    pixels = session.capture().pixels[top:bottom, left:right, :3]
    return float((pixels.max(axis=-1) > 16).mean()) > 0.5


def close_menu(session: Session, closed, what: str) -> None:
    """Escape until the menu is gone: the card takes the keyboard a few frames after it is drawn, and a key sent before is lost."""
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline:
        session.key("Escape", settle=0.6)
        if closed():
            return
    session.screenshot("menu-not-closed")
    focused = [(w["app_id"], w["focused"]) for w in session.windows()]
    raise AssertionError(f"Escape did not close the menu of {what}; the windows and their focus: {focused}")


def settled_window(session: Session, window_id: int, quiet: float = 2.0) -> dict:
    """The window once its place and size have not changed for `quiet` seconds: a new window is placed and sized after it maps."""
    last, since = None, time.monotonic()
    deadline = since + 60
    while time.monotonic() < deadline:
        window = next((w for w in session.windows() if w["id"] == window_id), None)
        now = None if window is None else (window["x"], window["y"], window["width"], window["height"])
        if now != last:
            last, since = now, time.monotonic()
        elif now is not None and time.monotonic() - since >= quiet:
            return window
        time.sleep(0.25)
    raise AssertionError(f"the window {window_id} did not stop moving or resizing")


def right_clicks_open_the_card(session: Session, locate, what: str) -> None:
    """Right clicks at the place `locate()` gives, one after another: each opens the window menu's card, and Escape closes it before
    the next. The place is found again before each click: a new window can still be moved into place after it has been drawn."""
    for attempt in range(CLICKS):
        x, y = locate()
        region = (x, y, min(x + CARD[0], session.size[2]), min(y + CARD[1], session.size[3]))
        # The window is listed as soon as it has a size, before its first picture is on the screen: the picture the menu is
        # compared with must be the window's, not the black behind it.
        deadline = time.monotonic() + 30
        while not window_drawn(session, region):
            if time.monotonic() > deadline:
                session.screenshot("window-not-drawn")
                shown = [(w["app_id"], w["x"], w["y"], w["width"], w["height"]) for w in session.windows()]
                raise AssertionError(f"{what} is not drawn in {region}; the windows: {shown}")
            time.sleep(0.5)
            x, y = locate()
            region = (x, y, min(x + CARD[0], session.size[2]), min(y + CARD[1], session.size[3]))
        # The pointer arrives from elsewhere each time, as a hand brings it, and the press lasts as long as a person's does.
        session.move(x + 160, y + 120)
        session.move(x, y)
        before = session.settled()
        session.click(button="right", settle=0.2, hold=HOLDS[attempt % len(HOLDS)])
        session.wait_until(
            lambda: card_drawn(session, before, region),
            8,
            f"click {attempt} on the header bar of {what} to open the window menu",
            interval=0.2,
        )
        close_menu(session, lambda: not card_drawn(session, before, region), f"click {attempt}")


def where(session: Session, window_id: int, dx: float | None, dy: int):
    """A function that gives the point `dx`, `dy` of the window now (its middle when `dx` is None)."""

    def locate() -> tuple[int, int]:
        window = next(w for w in session.windows() if w["id"] == window_id)
        return int(window["x"] + (window["width"] / 2 if dx is None else dx)), int(window["y"]) + dy

    return locate


def test_every_right_click_on_a_gtk_header_bar_opens_the_window_menu_the_first_time(start):
    session = start()
    session.run(["mkdir", "-p", "/tmp/bx-control"])
    env = {"GTK_A11Y": "none", "NO_AT_BRIDGE": "1", "GDK_BACKEND": "wayland", "BX_CLIENT_CONTROL": "/tmp/bx-control"}
    client = session.launch(["python3", str(CLIENT), "csd"], env=env, name="csd", timeout=60)
    session.wait_until(
        lambda: next((w for w in session.windows() if w["id"] == client.window["id"] and w["width"] > 300), None),
        30,
        "the GTK window to be sized",
    )
    settled_window(session, client.window["id"])
    # The middle of the header bar, away from its buttons.
    right_clicks_open_the_card(session, where(session, client.window["id"], None, 24), "a GTK window")


def test_every_right_click_on_the_nautilus_header_bar_opens_the_window_menu_the_first_time(start):
    """Nautilus is slow to start on a loaded machine: its not-responding dialog would cover the header, so the check is given time."""
    if subprocess.run(["which", "nautilus"], capture_output=True).returncode != 0:
        pytest.skip("Nautilus is not installed")
    session = start(alive=60000)
    env = {"GTK_A11Y": "none", "NO_AT_BRIDGE": "1", "GDK_BACKEND": "wayland"}
    client = session.launch(["nautilus", "--new-window", session.home], env=env, name="nautilus", timeout=90)
    session.wait_until(
        lambda: next((w for w in session.windows() if w["id"] == client.window["id"] and w["width"] > 300), None),
        60,
        "the Nautilus window to be sized",
    )
    # A click before the folder has loaded lands on a view that is still being made.
    session.wait_until(
        lambda: next(
            (w for w in session.windows() if w["id"] == client.window["id"] and w["title"] != "Loading…"), None
        ),
        60,
        "Nautilus to load its folder",
    )
    settled_window(session, client.window["id"], quiet=3.0)
    session.screenshot("nautilus-header")
    # The middle of Nautilus's header is its path bar, which takes a right click for itself. The title above the sidebar is empty
    # header: about 89 px right of the window's left edge and 23 px below its top.
    right_clicks_open_the_card(session, where(session, client.window["id"], 89, 23), "Nautilus")
