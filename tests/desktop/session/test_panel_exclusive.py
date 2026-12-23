"""Only one panel of the shell is up at a time, in a real Gnoblin session (`design/shell.md`, "Decisions").

A plugin whose panel opens says so with `bingux.panel.opened`, and every other plugin that holds a popup puts it away (the QML
shell did it with `closePanelsExcept`). Each test starts a headless Gnoblin with the plugins that own a popup the keyboard or the
pointer can open (search, the window strip, the window menu, the desktop menu, the emoji card and the capture selector) and two
terminals, opens one panel with real input, opens another, and reads which of them is still up: from screenshots for search, the
strip and the menus, and from the plugin's own status export for the emoji card and the capture selector.

* The search card is 660 px wide at a place the plugin works out; its two ends are outside the strip of two windows and outside the
  window menu, so a band at each end tells whether the card is up.
* The window menu is at the top left of the focused window, and the desktop menu where the pointer pressed, in the corner no window
  reaches.
"""

from __future__ import annotations

import json
import time

import pytest
from bxdesktop import Session, wlinput
from bxdesktop.kdl import Block, SessionConfig, native_plugin

pytestmark = pytest.mark.needs_gnoblin

BAR = 32
DOCK = 104
CARD_WIDTH = 660
CARD_HEIGHT = 64

# The plugins this file starts, by the name of their library.
LIBRARIES = {
    "search": "bingux-shell-search",
    "switcher": "bingux-shell-switcher",
    "window-tools": "bingux-shell-window-tools",
    "wallpaper": "bingux-shell-wallpaper",
    "emoji": "bingux-shell-emoji",
    "bingux-capture": "bingux-shell-capture",
}


@pytest.fixture
def libraries(plugin_stack):
    found = {name: plugin_stack.shell_plugin(library) for name, library in LIBRARIES.items()}
    missing = [LIBRARIES[name] for name, path in found.items() if path is None]
    if missing:
        pytest.skip(f"not built: {missing}: `cargo build --manifest-path shell/Cargo.toml`, then BINGUX_SHELL_TARGET")
    return found


@pytest.fixture(scope="session")
def tools(plugin_stack):
    """The programs the capture tool runs: the worker, and the one that owns the clipboard."""
    client = plugin_stack.shell_binary("bingux-shell-client")
    if client is None:
        pytest.skip("bingux-shell-client is not built: `cargo build --manifest-path shell/Cargo.toml`")
    clipboard = wlinput.build_image_clipboard(plugin_stack.shell_target / "test-tools")
    return {"client": client, "clipboard": clipboard}


@pytest.fixture
def start(request, plugin_stack, artifact_root, libraries, tools):
    """A function that starts a session with the six plugins and two terminals; every session it made is stopped afterwards."""
    sessions: list[Session] = []

    def start() -> Session:
        config = SessionConfig(
            renderer=request.config.getoption("--renderer"),
            plugins=(
                Block("window-switcher", switch=False),
                Block("window-menu", switch=False),
                Block("alerts", switch=False),
                native_plugin("search", libraries["search"], bar_height=BAR, dock_clearance=DOCK),
                native_plugin("switcher", libraries["switcher"]),
                native_plugin("window-tools", libraries["window-tools"]),
                native_plugin("wallpaper", libraries["wallpaper"]),
                native_plugin("emoji", libraries["emoji"]),
                native_plugin("bingux-capture", libraries["bingux-capture"]),
            ),
            # The bundled overview opens on the same bare Super tap: search is what answers it here.
            blocks=(Block("overview", switch=False),),
        )
        label = f"panels-{request.node.name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            # The desktop menu looks its programs up on the session's PATH, whatever the machine has built. The capture tool
            # starts its worker (the picture frozen under the selector) from the Cargo target.
            env={
                "BINGUX_SETTINGS_BIN": "bingux-settings",
                "BINGUX_SHELL_CLIENT": str(tools["client"]),
                "BINGUX_IMAGE_CLIPBOARD": str(tools["clipboard"]),
                "BINGUX_CAPTURE_SETTINGS_PATH": "/tmp/capture.ini",
            },
            # A person with a settings file has seen the first-login card: it is not in the way.
            home_files={".config/bingux/bingux.toml": "[desktop]\n"},
        )
        sessions.append(session)
        session.start()
        for name in LIBRARIES:
            session.wait_until(
                lambda name=name: plugin_state(session, name) == "running", 30, f"the {name} plugin to run"
            )
        for name in ("one", "two"):
            open_terminal(session, name)
        return session

    yield start
    for session in sessions:
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


def plugin_state(session: Session, name: str) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == name), {}).get("state")


def focused(session: Session) -> str | None:
    return next((window["title"] for window in session.windows() if window.get("focused")), None)


def open_terminal(session: Session, name: str):
    client = session.launch(["foot", "-T", name, "-a", name, "-W", "40x10", "sleep", "600"], title=name)
    session.wait_until(lambda: focused(session) == name, 10, f"{name} to take focus")
    time.sleep(0.5)
    return client


def switcher_status(session: Session) -> dict:
    """`switcher::status` of the plugin: JSON with `active`, `shown`, `selected` and `windows`."""
    answer = session.gnoblinctl("--json", "plugin", "call", "switcher::status").strip()

    def find(value):
        if isinstance(value, str):
            try:
                return find(json.loads(value))
            except ValueError:
                return None
        if isinstance(value, dict):
            if "active" in value:
                return value
            for inner in value.values():
                found = find(inner)
                if found is not None:
                    return found
        return None

    found = find(answer)
    assert found is not None, f"switcher::status answered {answer!r}"
    return found


# ---- reading what is up -------------------------------------------------------------------------------------------------------


def search_ends(session: Session) -> tuple[tuple[int, int, int, int], tuple[int, int, int, int]]:
    """Two boxes inside the search card, one at each end of its field: where the strip and the menus never reach."""
    _, _, width, height = session.size
    layer = height - BAR - DOCK
    top = round(BAR + max(16, min(layer * 0.38 - 34, layer - DOCK - 16 - CARD_HEIGHT)))
    left = (width - CARD_WIDTH) // 2
    right = left + CARD_WIDTH
    return (left + 4, top + 8, left + 40, top + CARD_HEIGHT - 8), (
        right - 40,
        top + 8,
        right - 4,
        top + CARD_HEIGHT - 8,
    )


def search_up(session: Session, blank, shot=None) -> bool:
    """Whether the search card is on screen, read at both ends of its field."""
    shot = shot or session.capture()
    return all(shot.changed_fraction(blank, box, tolerance=12) > 0.5 for box in search_ends(session))


def search_away(session: Session, blank, shot=None) -> bool:
    shot = shot or session.capture()
    return all(shot.changed_fraction(blank, box, tolerance=12) < 0.05 for box in search_ends(session))


def menu_box(session: Session, window: dict) -> tuple[int, int, int, int]:
    """Where the window menu is: 220 px wide, from the window's top left corner down 180 px (the bar keeps 40 px clear)."""
    left, top = max(window["x"], 8), max(window["y"], 40)
    return left + 4, top + 4, left + 200, top + 180


def menu_up(session: Session, blank, window: dict) -> bool:
    return session.capture().changed_fraction(blank, menu_box(session, window), tolerance=4) > 0.4


def menu_away(session: Session, blank, window: dict) -> bool:
    return session.capture().changed_fraction(blank, menu_box(session, window), tolerance=4) < 0.02


def wait_menu(session: Session, blank, window: dict) -> None:
    try:
        session.wait_until(lambda: menu_up(session, blank, window), 15, "the window menu to be drawn", interval=0.3)
    except TimeoutError:
        session.screenshot("menu-missing")
        raise


def window_of(session: Session, title: str) -> dict:
    return next(window for window in session.windows() if window["title"] == title)


def open_search(session: Session, blank) -> None:
    session.key("Super_L")
    session.wait_until(lambda: search_up(session, blank), 15, "the search card to be drawn", interval=0.3)


def open_strip(session: Session) -> None:
    """Alt+Tab with Alt held: the strip is up while Alt stays down."""
    session.key_down("Alt_L")
    session.key_tap("Tab")
    session.wait_until(lambda: switcher_status(session)["shown"], 15, "the strip to be shown", interval=0.3)


def let_go_of_alt(session: Session) -> None:
    session.key_up("Alt_L", settle=0.5)


# ---- the strip ----------------------------------------------------------------------------------------------------------------


def test_the_strip_closes_search_and_search_stays_closed_after_it(start):
    session = start()
    blank = session.settled()
    open_search(session, blank)
    session.screenshot("search-up")

    open_strip(session)
    session.screenshot("strip-up")
    session.wait_until(lambda: search_away(session, blank), 10, "the search card to go")
    # The strip is up and the card is not under it.
    assert switcher_status(session)["shown"]
    let_go_of_alt(session)
    session.wait_until(lambda: not switcher_status(session)["active"], 10, "the strip to end")
    shot = session.settled()
    assert search_away(session, blank, shot), "the card does not come back when the strip goes"
    session.log_report().assert_clean()


def test_search_opens_again_after_the_strip_closed_it(start):
    session = start()
    blank = session.settled()
    open_search(session, blank)
    open_strip(session)
    session.wait_until(lambda: search_away(session, blank), 10, "the search card to go")
    let_go_of_alt(session)
    session.wait_until(lambda: not switcher_status(session)["active"], 10, "the strip to end")
    session.settled()
    open_search(session, blank)
    session.key("Escape")
    session.wait_until(lambda: search_away(session, blank), 10, "the card to close")


# ---- the window menu ----------------------------------------------------------------------------------------------------------


def test_search_closes_the_window_menu(start):
    session = start()
    blank = session.settled()
    window = window_of(session, focused(session))

    # The menu is up, then search opens: only search is up.
    session.key("Alt_L", "space")
    wait_menu(session, blank, window)
    open_search(session, blank)
    session.wait_until(lambda: menu_away(session, blank, window), 10, "the window menu to go")
    session.screenshot("search-closed-the-menu")

    session.log_report().assert_clean()


def test_the_strip_closes_the_window_menu(start):
    session = start()
    blank = session.settled()
    window = window_of(session, focused(session))
    session.key("Alt_L", "space")
    wait_menu(session, blank, window)
    open_strip(session)
    session.wait_until(lambda: menu_away(session, blank, window), 10, "the window menu to go")
    let_go_of_alt(session)
    session.wait_until(lambda: not switcher_status(session)["active"], 10, "the strip to end")


# ---- the desktop menu ---------------------------------------------------------------------------------------------------------


def desktop_menu_box(session: Session) -> tuple[int, int, int, int]:
    """The corner where the desktop menu opens: the right 230 px at the bar's bottom, which no window reaches."""
    _, _, width, _ = session.size
    return width - 240, BAR + 60, width - 10, BAR + 200


def open_desktop_menu(session: Session, blank) -> None:
    _, _, width, _ = session.size
    session.click(width - 250, BAR + 60, button="right", settle=0.6)
    session.wait_until(
        lambda: session.capture().changed_fraction(blank, desktop_menu_box(session), tolerance=12) > 0.3,
        20,
        "the desktop menu to be drawn",
        interval=0.3,
    )


def desktop_menu_gone(session: Session, blank) -> bool:
    return session.capture().changed_fraction(blank, desktop_menu_box(session), tolerance=12) < 0.02


def test_the_strip_closes_the_desktop_menu(start):
    session = start()
    blank = session.settled()
    open_desktop_menu(session, blank)
    open_strip(session)
    session.wait_until(lambda: desktop_menu_gone(session, blank), 10, "the desktop menu to go")
    let_go_of_alt(session)
    session.wait_until(lambda: not switcher_status(session)["active"], 10, "the strip to end")


def test_search_closes_the_desktop_menu(start):
    session = start()
    blank = session.settled()
    open_desktop_menu(session, blank)
    open_search(session, blank)
    session.wait_until(lambda: desktop_menu_gone(session, blank), 10, "the desktop menu to go")
    session.log_report().assert_clean()


# ---- the emoji card and the capture selector ------------------------------------------------------------------------------------


def plugin_status(session: Session, call: str, key: str) -> dict:
    """What a plugin's status export answers: the JSON object that has `key`, found in the answer of `gnoblinctl --json plugin call`."""
    answer = session.gnoblinctl("--json", "plugin", "call", call).strip()

    def find(value):
        if isinstance(value, str):
            try:
                return find(json.loads(value))
            except ValueError:
                return None
        if isinstance(value, dict):
            if key in value:
                return value
            for inner in value.values():
                found = find(inner)
                if found is not None:
                    return found
        return None

    found = find(answer)
    assert found is not None, f"{call} answered {answer!r}"
    return found


def emoji_up(session: Session) -> bool:
    return plugin_status(session, "emoji::status", "visible")["visible"]


def capture_up(session: Session) -> bool:
    return plugin_status(session, "capture::status", "opened")["opened"]


def search_open(session: Session) -> bool:
    return plugin_status(session, "search::status", "open")["open"]


def open_emoji(session: Session) -> None:
    session.gnoblinctl("plugin", "call", "emoji::open")
    session.wait_until(lambda: emoji_up(session), 10, "the emoji card to open")
    time.sleep(0.5)


def open_capture(session: Session) -> None:
    session.gnoblinctl("plugin", "call", "capture::open")
    session.wait_until(lambda: capture_up(session), 15, "the capture selector to open")
    time.sleep(0.5)


def test_search_closes_the_emoji_card_and_the_card_closes_search(start):
    session = start()
    blank = session.settled()
    open_emoji(session)
    open_search(session, blank)
    session.wait_until(lambda: not emoji_up(session), 10, "the emoji card to go")
    # The other way: the card opens over nothing, and search goes.
    open_emoji(session)
    session.wait_until(lambda: search_away(session, blank), 10, "the search card to go")
    assert emoji_up(session)
    session.log_report().assert_clean()


def test_the_strip_closes_the_emoji_card(start):
    session = start()
    open_emoji(session)
    open_strip(session)
    session.wait_until(lambda: not emoji_up(session), 10, "the emoji card to go")
    let_go_of_alt(session)
    session.wait_until(lambda: not switcher_status(session)["active"], 10, "the strip to end")


def test_search_closes_the_capture_selector_and_the_selector_closes_search(start):
    session = start()
    blank = session.settled()
    open_capture(session)
    open_search(session, blank)
    session.wait_until(lambda: not capture_up(session), 10, "the capture selector to go")
    # The other way: the selector opens, and search goes. The selector shows the picture it froze of the desktop, which still has
    # the card in it, so that is read from the plugin's status and not from the screen.
    open_capture(session)
    session.wait_until(lambda: not search_open(session), 10, "the search card to go")
    assert capture_up(session)
    session.screenshot("selector-over-the-frozen-desktop")
    session.log_report().assert_clean()


def test_the_strip_closes_the_capture_selector(start):
    session = start()
    open_capture(session)
    open_strip(session)
    session.wait_until(lambda: not capture_up(session), 10, "the capture selector to go")
    let_go_of_alt(session)
    session.wait_until(lambda: not switcher_status(session)["active"], 10, "the strip to end")


def test_the_emoji_card_and_the_capture_selector_close_each_other(start):
    session = start()
    open_emoji(session)
    open_capture(session)
    session.wait_until(lambda: not emoji_up(session), 10, "the emoji card to go")
    open_emoji(session)
    session.wait_until(lambda: not capture_up(session), 10, "the capture selector to go")
    assert emoji_up(session)
    session.log_report().assert_clean()
