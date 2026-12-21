"""The window tools in a real Gnoblin session (design/surfaces/window-tools.md): the window menu, the not-responding dialog, the
display labels, the move and resize hint and the first-login card.

Each test starts its own headless Gnoblin with only the `window-tools` plugin of the Bingux shell (Gnoblin's bundled `window-menu`
and `alerts` are switched off in `config.kdl`: two of each would answer one request) and, unless it is about the introduction, a
`bingux.toml` in the home, which makes the person an existing user for whom the first-login card never shows. What each test
checks is read from screenshots (the words are read with Tesseract) and from the compositor.

Differences from the QML shell that remain, each with its reason:

* The card of the window menu has the shell's menu card (the rows 38 px, the fill the popover colour), as the other menus of the
  shell port have; the QML's own `TrayMenu` is the reference for it and `design/surfaces/menu.md` lists what differs.
* "Always on Visible Workspace" is not a row: the compositor has no sticky windows to set. Snap assist and pad help are not
  ported either (design/surfaces/window-tools.md, "What the Gnoblin SDK cannot do yet").
* The dialogs have no 12 px transparent margin round the card, which the QML's panel window had: the card is the surface.
* A display label fades in and out only under `--renderer gles`: the software renderer has no program effects, which the plugin
  takes (as the QML takes software rendering) for reduced motion.
"""

from __future__ import annotations

import json
import time

import pytest
from bxdesktop import Session
from bxdesktop.imaging import Screenshot, centre, ocr_available
from bxdesktop.kdl import Block, SessionConfig, program_plugin

pytestmark = [
    pytest.mark.needs_gnoblin,
    pytest.mark.skipif(not ocr_available(), reason="tesseract is not installed: the cards' words are read from the screen"),
]

EXISTING_USER = {".config/bingux/bingux.toml": "[desktop]\n"}


@pytest.fixture
def binary(plugin_stack):
    program = plugin_stack.shell_binary("bingux-shell-window-tools")
    if program is None:
        pytest.skip(
            "bingux-shell-window-tools is not built: `cargo build --manifest-path shell/Cargo.toml -p bingux-shell-window-tools`"
            " and set BINGUX_SHELL_TARGET"
        )
    return program


@pytest.fixture
def start(request, plugin_stack, artifact_root, binary):
    """A function that starts a session with the window tools; every session it made is stopped afterwards."""
    sessions: list[Session] = []

    def start(files: dict[str, bytes | str] | None = None, env: dict[str, str] | None = None) -> Session:
        config = SessionConfig(
            renderer=request.config.getoption("--renderer"),
            plugins=(
                Block("window-menu", switch=False),
                Block("alerts", switch=False),
                Block("window-management", (("check-alive-timeout", 1500),)),
                program_plugin("window-tools", binary),
            ),
        )
        label = f"window-tools-{request.node.name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            env=env or {},
            home_files=EXISTING_USER if files is None else files,
        )
        sessions.append(session)
        session.start()
        session.wait_until(lambda: plugin_state(session) == "running", 30, "the window-tools plugin to run")
        return session

    yield start
    for session in sessions:
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


def plugin_state(session: Session) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == "window-tools"), {}).get("state")


def call(session: Session, name: str, *args: str) -> str:
    """What the plugin's export answers (the JSON text it returns)."""
    answer = session.gnoblinctl("--json", "plugin", "call", name, *args).strip()
    try:
        value = json.loads(answer)
    except ValueError:
        return answer
    if isinstance(value, dict):
        for inner in value.values():
            if isinstance(inner, str):
                return inner
    return value if isinstance(value, str) else answer


def open_terminal(session: Session, name: str = "files"):
    client = session.launch(["foot", "-T", name, "-a", name, "-W", "50x14", "sleep", "600"], title=name)
    session.wait_until(
        lambda: next((w for w in session.windows() if w["id"] == client.window["id"] and w.get("focused")), None),
        10,
        f"{name} to take focus",
    )
    time.sleep(0.5)
    return client


def window_now(session: Session, client) -> dict:
    return next(window for window in session.windows() if window["id"] == client.window["id"])


def titlebar(session: Session, client) -> tuple[int, int]:
    """A point on the window's title bar, away from its buttons."""
    window = window_now(session, client)
    top = int(window["y"])
    return int(window["x"] + window["width"] / 3), (top - 14 if top >= 28 else top + 14)


def look(session: Session):
    """The screen as Tesseract reads it best: light text on a dark card is inverted to dark on light."""
    shot = session.capture()
    return Screenshot(path=shot.path, pixels=255 - shot.pixels)


def words(shot, box=None) -> set[str]:
    return {word.text.strip(".,:;“”\"") for word in shot.words(box, scale=2)}


def read_until(session: Session, wanted: list[str], box=None, timeout: float = 20.0):
    """A screenshot in which every word of `wanted` is read. On a timeout the screen is kept, with what was read."""
    try:
        return session.wait_until(
            lambda: (lambda shot: shot if all(shot.find_text(phrase, box) for phrase in wanted) else None)(look(session)),
            timeout,
            f"{wanted} to be on the screen",
            interval=0.5,
        )
    except TimeoutError as error:
        shot = session.screenshot("never-read")
        raise AssertionError(f"{error}; the screen read as {sorted(words(shot))}") from error


def open_menu(session: Session, client):
    x, y = titlebar(session, client)
    session.click(x, y, button="right", settle=0.6)
    return read_until(session, ["Maximize", "Close"], (0, 0, session.size[2], session.size[3]))


# ---- the window menu ------------------------------------------------------------------------------------------------------------


def test_a_right_click_on_the_title_bar_opens_the_window_menu_with_its_rows(start):
    session = start()
    client = open_terminal(session)
    x, y = titlebar(session, client)
    shot = open_menu(session, client)
    session.screenshot("window-menu")
    for row in ("Hide", "Maximize", "Move", "Resize", "Always on Top", "Close"):
        assert shot.find_text(row), f"the menu has a {row} row: {sorted(words(shot))}"
    assert not shot.find_text("Restore"), "a window that is neither maximised nor hidden has no Restore row"
    assert not shot.find_text("Monitor"), "one output has no monitor rows"
    # The card opens at the click: its top left corner is 1 px from the point, not centred or elsewhere.
    row = shot.find_text("Maximize")
    assert row is not None and abs(row[0] - x) < 80 and row[1] > y, f"the card is at the click ({x}, {y}): {row}"


def test_escape_and_a_press_outside_close_the_menu(start):
    session = start()
    client = open_terminal(session)
    open_menu(session, client)
    session.key_tap("Escape", settle=0.8)
    session.wait_until(lambda: not look(session).find_text("Maximize"), 10, "Escape to close the menu")
    open_menu(session, client)
    session.click(session.size[2] - 100, session.size[3] - 100, settle=0.8)
    session.wait_until(lambda: not look(session).find_text("Maximize"), 10, "a press outside to close the menu")
    assert window_now(session, client), "the window is still there"


def test_maximize_makes_the_window_fill_the_output_and_the_menu_then_offers_restore(start):
    session = start()
    client = open_terminal(session)
    shot = open_menu(session, client)
    box = shot.find_text("Maximize")
    session.click(*centre(box), settle=0.8)
    session.wait_until(lambda: window_now(session, client).get("maximised"), 10, "the window to be maximised")
    width = window_now(session, client)["width"]
    assert width >= session.size[2] - 4, f"the window is as wide as the output: {width}"
    shot = open_menu_when_maximised(session, client)
    assert shot.find_text("Restore") and not shot.find_text("Resize"), "Restore replaces Maximize, and Resize goes"
    session.screenshot("window-menu-maximised")
    session.click(*centre(shot.find_text("Restore")), settle=0.8)
    session.wait_until(lambda: not window_now(session, client).get("maximised"), 10, "the window to be restored")


def open_menu_when_maximised(session: Session, client):
    x, y = titlebar(session, client)
    session.click(x, y, button="right", settle=0.6)
    return read_until(session, ["Restore", "Close"])


def test_hide_minimises_the_window(start):
    session = start()
    client = open_terminal(session)
    shot = open_menu(session, client)
    session.click(*centre(shot.find_text("Hide")), settle=0.8)
    session.wait_until(lambda: window_now(session, client).get("minimised"), 10, "the window to be hidden")


def test_close_closes_the_window(start):
    session = start()
    client = open_terminal(session)
    shot = open_menu(session, client)
    session.click(*centre(shot.find_text("Close")), settle=0.8)
    session.wait_until(lambda: not session.windows(), 15, "the window to close")


def test_always_on_top_is_ticked_once_chosen(start):
    session = start()
    client = open_terminal(session)
    shot = open_menu(session, client)
    before = shot.find_text("Always on Top")
    session.click(*centre(before), settle=0.8)
    shot = open_menu(session, client)
    after = shot.find_text("Always on Top")
    assert after is not None
    session.screenshot("window-menu-above")
    # The tick is a glyph after the label: pixels there that were not there before.
    box = (after[2] + 4, after[1] - 2, after[2] + 40, after[3] + 2)
    assert shot.distinct_colours(box) > 3, "a tick follows the label of a row that is on"


def test_alt_space_opens_the_menu_of_the_focused_window(start):
    session = start()
    open_terminal(session)
    session.key("Alt_L", "space")
    read_until(session, ["Maximize", "Close"])
    session.screenshot("window-menu-keys")


# ---- the move and resize hint ----------------------------------------------------------------------------------------------------


def test_move_shows_a_hint_until_the_keys_end_it(start):
    session = start()
    client = open_terminal(session)
    before = window_now(session, client)
    shot = open_menu(session, client)
    session.click(*centre(shot.find_text("Move")), settle=1.0)
    hint = read_until(session, ["Move", "Return"], (0, 0, session.size[2] // 2, 200))
    session.screenshot("move-hint")
    session.key_tap("Right", settle=0.4)
    session.key_tap("Return", settle=0.8)
    session.wait_until(lambda: not look(session).find_text("Return"), 10, "the hint to go with the mode")
    assert window_now(session, client)["x"] > before["x"], "an arrow key moved the window"
    assert hint is not None


def test_alt_f8_resizes_with_its_hint_and_escape_puts_the_window_back(start):
    session = start()
    client = open_terminal(session)
    before = window_now(session, client)
    session.key("Alt_L", "F8")
    read_until(session, ["Resize", "Escape"], (0, 0, session.size[2] // 2, 200))
    session.screenshot("resize-hint")
    session.key_tap("Right", settle=0.4)
    session.key_tap("Escape", settle=0.8)
    session.wait_until(lambda: not look(session).find_text("Escape"), 10, "the hint to go")
    assert window_now(session, client)["width"] == before["width"], "Escape put the size back"


# ---- not responding -------------------------------------------------------------------------------------------------------------


def stop_program(session: Session, client, sig: str) -> None:
    pid = window_now(session, client).get("pid")
    session.run(["kill", f"-{sig}", str(pid)])


def test_a_window_that_stops_answering_gets_a_dialog_and_wait_keeps_it_away(start):
    session = start()
    client = open_terminal(session, "stuck")
    stop_program(session, client, "STOP")
    try:
        shot = read_until(session, ["not responding", "Wait", "Force"], timeout=40)
        session.screenshot("not-responding")
        assert shot.find_text("stuck"), "the dialog names the window"
        session.click(*centre(shot.find_text("Wait")), settle=1.0)
        session.wait_until(lambda: not look(session).find_text("not responding"), 10, "Wait to close the dialog")
        time.sleep(3.0)
        assert not look(session).find_text("not responding"), "it does not come back while the window stays stuck"
    finally:
        stop_program(session, client, "CONT")


def test_force_quit_ends_the_program_and_the_dialog_goes(start):
    session = start()
    client = open_terminal(session, "stuck")
    stop_program(session, client, "STOP")
    shot = read_until(session, ["not responding", "Force"], timeout=40)
    time.sleep(0.7)  # a press on its way when the dialog opened must not take it
    session.click(*centre(shot.find_text("Force")), settle=1.0)
    session.wait_until(lambda: not session.windows(), 15, "the window to go with its program")
    session.wait_until(lambda: not look(session).find_text("not responding"), 10, "the dialog to go")


def test_escape_in_the_dialog_waits_and_a_window_that_answers_again_closes_it(start):
    session = start()
    client = open_terminal(session, "stuck")
    stop_program(session, client, "STOP")
    read_until(session, ["not responding"], timeout=40)
    session.key_tap("Escape", settle=1.0)
    session.wait_until(lambda: not look(session).find_text("not responding"), 10, "Escape to wait")
    stop_program(session, client, "CONT")
    session.wait_until(lambda: not window_now(session, client).get("unresponsive"), 15, "the window to answer again")


# ---- the display labels --------------------------------------------------------------------------------------------------------


def connector(session: Session) -> str:
    return session._objects("output")[0].get("connector") or session._objects("output")[0].get("name")


def test_a_label_names_the_output_and_goes_when_hidden(start):
    session = start()
    name = connector(session)
    answer = json.loads(call(session, "window-tools::identify", json.dumps([name])))
    assert answer == {"ok": True, "labelled": [name]}, answer
    shot = read_until(session, [name], timeout=20)
    session.screenshot("identify")
    assert shot.find_text("1"), "the number is on the card"
    hidden = json.loads(call(session, "window-tools::identify-hide"))
    assert hidden.get("ok") is True, hidden
    session.wait_until(lambda: not look(session).find_text(name), 10, "the label to go")


def test_a_request_that_is_not_valid_is_refused_and_a_name_that_is_not_an_output_labels_nothing(start):
    session = start()
    refused = json.loads(call(session, "window-tools::identify", "[]"))
    assert refused["ok"] is False and "1 to 16" in refused["error"], refused
    absent = json.loads(call(session, "window-tools::identify", json.dumps(["Nowhere-9"])))
    assert absent == {"ok": True, "labelled": []}, absent
    time.sleep(1.0)
    assert look(session).is_blank(), "no label for a connector that is not there"


def test_a_label_goes_by_itself_after_five_seconds(start):
    session = start()
    name = connector(session)
    call(session, "window-tools::identify", json.dumps([name]))
    read_until(session, [name], timeout=20)
    session.wait_until(lambda: not look(session).find_text(name), 15, "the label to go on its own")


# ---- the first-login card ------------------------------------------------------------------------------------------------------


def test_a_new_person_sees_the_introduction_once(start):
    session = start(files={})
    shot = read_until(session, ["Welcome to Bingux", "Got it", "Open Settings"], timeout=30)
    session.screenshot("introduction")
    for keys in ("Alt + Tab", "Super + Space", "Right-click wallpaper"):
        assert shot.find_text(keys.split(" ")[0]), keys
    state = session.root / "home" / ".local" / "state" / "bingux" / "first-login" / "intro.json"
    session.key_tap("Return", settle=1.0)  # "Got it" has the keyboard
    session.wait_until(lambda: not look(session).find_text("Welcome"), 10, "the card to go")
    assert json.loads(state.read_text())["completed"] is True
    assert json.loads(call(session, "window-tools::intro", "status")) == {"open": False}
    # Asked for again, it shows although it has been seen.
    call(session, "window-tools::intro", "show")
    read_until(session, ["Welcome to Bingux"], timeout=15)
    session.key_tap("Escape", settle=1.0)
    session.wait_until(lambda: not look(session).find_text("Welcome"), 10, "Escape to dismiss it")


def test_a_person_with_files_of_their_own_never_sees_it(start):
    session = start()
    time.sleep(4.0)
    assert not look(session).find_text("Welcome"), "an existing user is not welcomed"
    state = session.root / "home" / ".local" / "state" / "bingux" / "first-login" / "intro.json"
    assert json.loads(state.read_text())["completed"] is True
