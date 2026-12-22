"""The window frames of the Bingux shell in a real Gnoblin session (design/surfaces/window-frames.md).

Each test starts its own headless Gnoblin with the `bingux-window-frames` plugin (Gnoblin's bundled `window-frames` is switched off in
`config.kdl`: two of them would draw two bars). A terminal, foot, asks for a server-side frame, so it gets the plugin's.

The tests press the real virtual pointer, and read what happened from the compositor (the window's place and state) and from the
plugin's own `window-frames::status` (where each node is and what it is labelled, read back from the tree), and from screenshots
for what only pixels show: the colours of the bar in each scheme, the red of the close button under the pointer. They run on
both renderers (`--renderer software` and `gles`).

Differences from the QML shell and from a bingux-ui window that remain, each with its reason:

* A window that does not have the keyboard is drawn with its title and glyphs in the muted ink. A bingux-ui window's own header
  does not dim, because the window knows nothing of the focus of the others; the compositor does.
* The accent does not show in the bar: a header bar has none, so the frame is the same under every accent (tested).
"""

from __future__ import annotations

import json
import os
import time

import numpy as np
import pytest
from bxdesktop import Session
from bxdesktop.kdl import Block, SessionConfig, native_plugin

pytestmark = [pytest.mark.needs_gnoblin]

# `Palette::dark().sidebar` and `Palette::light().sidebar` of bingux-ui: the chrome tone a header bar is filled with.
CHROME = {"prefer-dark": (0x2E, 0x2E, 0x32), "prefer-light": (0xEB, 0xEB, 0xED)}
# `Paint::Danger` under the pointer: the close button's red.
BAR = 48
FRAME = 49
REACH = 20


@pytest.fixture
def binary(plugin_stack):
    program = plugin_stack.shell_plugin("bingux-shell-window-frames")
    if program is None:
        pytest.skip(
            "bingux-shell-window-frames is not built: `cargo build --manifest-path shell/Cargo.toml -p bingux-shell-window-frames`"
            " and set BINGUX_SHELL_TARGET"
        )
    return program


@pytest.fixture
def start(request, plugin_stack, artifact_root, binary):
    """A function that starts a session with the window frames; every session it made is stopped afterwards."""
    sessions: list[Session] = []

    def start(
        *,
        scheme: str = "prefer-dark",
        accent: str = "blue",
        state: tuple[tuple[str, object], ...] = (),
        rules: tuple[Block, ...] = (),
        reach: int | None = None,
        env: dict[str, str] | None = None,
        label: str | None = None,
    ) -> Session:
        settings = {} if reach is None else {"resize_reach": reach}
        plugins = [Block("window-frames", switch=False), native_plugin("bingux-window-frames", binary, **settings)]
        if state:
            plugins.append(Block("window-state", state))
        blocks = (Block("window-rules", children=rules),) if rules else ()
        config = SessionConfig(renderer=request.config.getoption("--renderer"), plugins=tuple(plugins), blocks=blocks)
        name = f"window-frames-{label or request.node.name}"
        session = Session(
            plugin_stack,
            artifact_root / name,
            name=name,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            env={"BINGUX_COLOR_SCHEME": scheme, "BINGUX_ACCENT": accent, "BINGUX_REDUCED_MOTION": "1", **(env or {})},
        )
        sessions.append(session)
        session.start()
        session.wait_until(lambda: plugin_state(session) == "running", 30, "the window-frames plugin to run")
        return session

    yield start
    for session in sessions:
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


def plugin_state(session: Session) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == "bingux-window-frames"), {}).get("state")


def status(session: Session) -> dict:
    """What the plugin reads back from the tree: every frame's nodes, and what the painter has drawn."""
    answer = session.gnoblinctl("--json", "plugin", "call", "window-frames::status").strip()
    value = json.loads(answer)
    if isinstance(value, dict):
        value = next((inner for inner in value.values() if isinstance(inner, str)), answer)
    return json.loads(value) if isinstance(value, str) else value


def frame_of(session: Session, client) -> dict | None:
    return next((frame for frame in status(session)["frames"] if frame["app_id"] == client.window["app_id"]), None)


def add_rule(session: Session, name: str, x: int, y: int, width: int, height: int) -> None:
    """A window rule that opens the app `name` with its content at (x, y) and at a size, floating. A window request through
    `gnoblinctl window call ... move` is refused while a plugin holds the tree, so a window is put where a test wants it by a rule."""
    config = session.root / "home" / ".config" / "gnoblin" / "config.kdl"
    text = config.read_text()
    # `position` is where the window's top left goes: the room the frame takes is above the content.
    rule = f'    rule "place-{name}" {{\n        match app-id="{name}"\n        position {x} {y - FRAME}\n        size {width} {height}\n    }}\n'
    if "window-rules {\n" in text:
        text = text.replace("window-rules {\n", "window-rules {\n" + rule, 1)
    else:
        text += "\nwindow-rules {\n" + rule + "}\n"
    config.write_text(text)
    session.gnoblinctl("config", "reload")
    time.sleep(0.8)


def open_terminal(
    session: Session, name: str = "frame", *command: str, size: str = "50x14", at: tuple[int, ...] | None = None
):
    """A foot terminal named `name`. `at` is (x, y) or (x, y, width, height) of its content: it opens there, floating (500 x 320 by
    default). Its size is exactly that, not rounded to whole cells."""
    if at is not None:
        add_rule(session, name, at[0], at[1], at[2] if len(at) > 2 else 500, at[3] if len(at) > 3 else 320)
    argv = command or ("sleep", "600")
    client = session.launch(["foot", "-T", name, "-a", name, "-W", size, "-o", "resize-by-cells=no", *argv], title=name)
    session.wait_until(
        lambda: next((w for w in session.windows() if w["id"] == client.window["id"] and w.get("focused")), None),
        10,
        f"{name} to take focus",
    )
    session.wait_until(lambda: frame_of(session, client), 10, f"{name} to have a frame")
    time.sleep(0.4)
    return client


def window_now(session: Session, client) -> dict:
    """The window as `gnoblinctl window list` shows it, with its frame's `maximised` and `minimised` where the window has a frame."""
    window = next(window for window in session.windows() if window["id"] == client.window["id"])
    frame = frame_of(session, client)
    return {
        **window,
        "maximised": bool(frame and frame.get("maximised")),
        "minimised": bool(frame and frame.get("minimised")),
    }


def rect(window: dict) -> tuple[int, int, int, int]:
    return int(window["x"]), int(window["y"]), int(window["width"]), int(window["height"])


def bar_point(window: dict, dx: float, dy: float) -> tuple[int, int]:
    """A point on the bar: `dx` from the content's left edge, `dy` down from the top of the bar."""
    return int(window["x"] + dx), int(window["y"] - FRAME + dy)


def button_point(window: dict, frame: dict, at: int) -> tuple[int, int]:
    """The middle of window button `at` as the compositor holds it."""
    button = frame["buttons"][at]
    return int(window["x"] + button["x"] + button["width"] / 2), int(
        window["y"] - FRAME + button["y"] + button["height"] / 2
    )


def wait_state(session: Session, client, check, what: str, timeout: float = 10.0) -> dict:
    """The window, with the state the compositor's window object does not list (`maximised`, `minimised`: the plugin reads them from
    the tree), once `check` holds of it."""
    return session.wait_until(
        lambda: (lambda window: window if check(window) else None)(window_now(session, client)), timeout, what
    )


def pixel(shot, x: int, y: int) -> tuple[int, int, int]:
    return tuple(int(value) for value in shot.pixels[y, x])


def close_to(colour: tuple[int, int, int], want: tuple[int, int, int], tolerance: int = 6) -> bool:
    return all(abs(a - b) <= tolerance for a, b in zip(colour, want, strict=True))


# ---- what a frame is -----------------------------------------------------------------------------------------------------------


def test_a_terminal_gets_a_bar_three_buttons_and_eight_handles_where_the_plugin_says(start):
    session = start()
    client = open_terminal(session, "bar", at=(300, 200))
    window = window_now(session, client)
    frame = frame_of(session, client)
    assert frame["bar"]["x"] == 0 and frame["bar"]["y"] == -FRAME and frame["bar"]["height"] == FRAME
    assert frame["bar"]["width"] == 500, "the bar is as wide as the window"
    assert frame["title"] == "bar", "the bar's label is the window's title"
    labels = [button["label"] for button in frame["buttons"]]
    assert labels == ["window-minimize-symbolic", "window-maximize-symbolic", "window-close-symbolic"]
    close = frame["buttons"][2]
    # The close circle ends 8 px from the right edge; its 32 px target is centred on it.
    assert close["x"] + (close["width"] + 24) / 2 == 500 - 8
    assert (close["y"], close["width"], close["height"]) == (8, 32, 32)
    assert len(frame["handles"]) == 8 and all(handle["visible"] for handle in frame["handles"])
    right = frame["handles"][3]
    assert (right["x"], right["y"], right["width"], right["height"]) == (500, -FRAME, REACH, 320 + FRAME)
    # What the layout leaves above the content is the bar and its hairline: the window's content is where we put it, and the
    # bar is drawn in the 49 px above.
    shot = session.screenshot("framed")
    assert close_to(pixel(shot, window["x"] + 12, window["y"] - FRAME + 20), CHROME["prefer-dark"]), (
        "the bar is the chrome tone of the dark scheme"
    )
    assert not close_to(pixel(shot, window["x"] + 12, window["y"] - 1), CHROME["prefer-dark"], 2), (
        "the hairline under the bar is not the fill"
    )
    assert session.log_report().errors == []


def test_the_bar_is_the_light_chrome_tone_in_the_light_scheme(start):
    session = start(scheme="prefer-light")
    client = open_terminal(session, "light", at=(300, 200))
    window = window_now(session, client)
    shot = session.screenshot("light")
    assert close_to(pixel(shot, window["x"] + 12, window["y"] - FRAME + 20), CHROME["prefer-light"])


def test_the_accent_does_not_show_in_the_bar(start):
    shots = []
    for accent in ("blue", "red"):
        session = start(accent=accent, label=f"accent-{accent}")
        client = open_terminal(session, "accent", at=(300, 200))
        window = window_now(session, client)
        time.sleep(0.5)
        shots.append((session.screenshot(f"accent-{accent}"), window))
    (blue, window), (red, _) = shots
    box = (int(window["x"]), int(window["y"]) - FRAME, int(window["x"]) + 500, int(window["y"]))
    left, top, right, bottom = box
    assert np.array_equal(blue.pixels[top:bottom, left:right], red.pixels[top:bottom, left:right]), (
        "the bar of a bingux-ui window has no accent in it, and neither has the frame"
    )


# ---- the pointer on the bar --------------------------------------------------------------------------------------------------


def test_a_press_and_drag_on_the_bar_moves_the_window_by_as_far_as_the_pointer_went(start):
    session = start()
    client = open_terminal(session, "drag", at=(300, 250))
    window = window_now(session, client)
    start_at = bar_point(window, 120, 24)
    session.drag(start_at, (start_at[0] + 140, start_at[1] + 90), steps=10)
    moved = wait_state(session, client, lambda w: abs(w["x"] - 300) > 100, "the window to follow the drag")
    assert abs(moved["x"] - 440) <= 2 and abs(moved["y"] - 340) <= 2, (
        f"moved by the pointer's 140 and 90, now at {rect(moved)}"
    )
    assert rect(moved)[2:] == (500, 320), "a move does not resize"
    after = frame_of(session, client)
    assert after["bar"]["y"] == -FRAME, "the bar moved with the window"


def test_a_press_that_does_not_move_four_pixels_is_a_click_and_moves_nothing(start):
    session = start()
    client = open_terminal(session, "still", at=(300, 250))
    window = window_now(session, client)
    x, y = bar_point(window, 120, 24)
    session.move(x, y)
    session.press()
    session.move(x + 2, y + 1, settle=0.1)
    session.release()
    time.sleep(0.4)
    assert rect(window_now(session, client)) == rect(window)


def test_a_double_click_on_the_bar_maximises_and_the_next_restores(start):
    session = start()
    client = open_terminal(session, "double", at=(300, 250))
    window = window_now(session, client)
    x, y = bar_point(window, 150, 24)
    session.click(x, y, settle=0.05)
    session.click(settle=0.5)
    maximised = wait_state(session, client, lambda w: w.get("maximised"), "the window to maximise")
    assert maximised["width"] >= session.size[2] - 2, "it fills the output's width"
    frame = frame_of(session, client)
    assert frame["buttons"][1]["label"] == "window-restore-symbolic", "its maximise button is the restore button"
    assert all(not handle["visible"] for handle in frame["handles"]), "a maximised window has no handles"
    x, y = bar_point(maximised, 150, 24)
    session.click(x, y, settle=0.05)
    session.click(settle=0.5)
    restored = wait_state(session, client, lambda w: not w.get("maximised"), "the window to be restored")
    assert rect(restored)[2:] == (500, 320), f"back at its size, {rect(restored)}"
    assert frame_of(session, client)["buttons"][1]["label"] == "window-maximize-symbolic"


def test_a_middle_click_and_a_right_click_do_what_the_window_settings_say(start):
    session = start(
        state=(("action-middle-click-titlebar", "toggle-maximize"), ("action-right-click-titlebar", "minimize"))
    )
    client = open_terminal(session, "clicks", at=(300, 250))
    window = window_now(session, client)
    x, y = bar_point(window, 150, 24)
    session.click(x, y, button="middle")
    wait_state(session, client, lambda w: w.get("maximised"), "a middle click to maximise")
    window = window_now(session, client)
    x, y = bar_point(window, 150, 24)
    session.click(x, y, button="middle")
    wait_state(session, client, lambda w: not w.get("maximised"), "a second middle click to restore")
    window = window_now(session, client)
    x, y = bar_point(window, 150, 24)
    session.click(x, y, button="right")
    wait_state(session, client, lambda w: w.get("minimised"), "a right click to minimise")


# ---- the window buttons --------------------------------------------------------------------------------------------------------


def test_the_minimise_button_minimises_and_the_maximise_button_maximises_and_restores(start):
    session = start()
    client = open_terminal(session, "buttons", at=(300, 250))
    window = window_now(session, client)
    frame = frame_of(session, client)
    session.click(*button_point(window, frame, 1))
    maximised = wait_state(session, client, lambda w: w.get("maximised"), "the maximise button to maximise")
    assert maximised["width"] >= session.size[2] - 2
    frame = frame_of(session, client)
    assert frame["buttons"][1]["label"] == "window-restore-symbolic"
    session.click(*button_point(maximised, frame, 1))
    restored = wait_state(session, client, lambda w: not w.get("maximised"), "the restore button to restore")
    assert rect(restored)[2:] == (500, 320)
    frame = frame_of(session, client)
    session.click(*button_point(restored, frame, 0))
    wait_state(session, client, lambda w: w.get("minimised"), "the minimise button to minimise")


def test_the_close_button_closes_the_window(start):
    session = start()
    client = open_terminal(session, "closing", at=(300, 250))
    window = window_now(session, client)
    frame = frame_of(session, client)
    session.click(*button_point(window, frame, 2))
    session.wait_until(
        lambda: all(w["id"] != client.window["id"] for w in session.windows()) or None,
        10,
        "the close button to close the window",
    )
    session.wait_until(lambda: not status(session)["frames"] or None, 10, "the frame to go with its window")


def test_a_button_shows_the_pointer_over_it_and_held_on_it_and_a_release_elsewhere_does_nothing(start):
    session = start()
    client = open_terminal(session, "hover", at=(300, 250))
    window = window_now(session, client)
    frame = frame_of(session, client)
    x, y = button_point(window, frame, 2)
    rest = session.screenshot("rest")
    red = (0xE0, 0x1B, 0x24)
    assert not close_to(pixel(rest, x, y - 8), red, 40)
    session.move(x, y)
    session.wait_until(
        lambda: frame_of(session, client)["buttons"][2]["tags"] == ["hover"] or None,
        5,
        "the close button to be hovered",
    )
    over = session.screenshot("over")
    session.press()
    session.wait_until(
        lambda: frame_of(session, client)["buttons"][2]["tags"] == ["hover", "pressed"] or None,
        5,
        "the close button to be pressed",
    )
    held = session.screenshot("held")
    # Under the pointer the close circle is a danger fill, darker while held.
    assert pixel(over, x, y - 9) != pixel(rest, x, y - 9), "the hover draws a fill"
    assert pixel(held, x, y - 9) != pixel(over, x, y - 9), "holding the button down draws another"
    r, g, b = pixel(over, x, y - 9)
    assert r > g + 40 and r > b + 40, f"the close button lights red under the pointer: {(r, g, b)}"
    # Let go away from the button: nothing is closed.
    session.move(x - 200, y + 150, settle=0.2)
    session.release()
    time.sleep(0.6)
    assert any(w["id"] == client.window["id"] for w in session.windows()), "a release off the button does not close"
    assert frame_of(session, client)["buttons"][2]["tags"] == []


# ---- the resize handles ----------------------------------------------------------------------------------------------------


HANDLES = ["top", "bottom", "left", "right", "top-left", "top-right", "bottom-left", "bottom-right"]


@pytest.mark.parametrize("which", range(8), ids=HANDLES)
def test_a_press_on_each_handle_resizes_the_window_from_that_side_or_corner(start, which):
    session = start()
    client = open_terminal(session, f"handle-{HANDLES[which]}", at=(300, 250))
    window = window_now(session, client)
    frame = frame_of(session, client)
    handle = frame["handles"][which]
    start_at = (
        int(window["x"] + handle["x"] + handle["width"] / 2),
        int(window["y"] + handle["y"] + handle["height"] / 2),
    )
    name = HANDLES[which]
    dx = -1 if "left" in name else 1 if "right" in name else 0
    dy = -1 if "top" in name else 1 if "bottom" in name else 0
    end_at = (start_at[0] + 60 * dx, start_at[1] + 50 * dy)
    session.drag(start_at, end_at, steps=10)
    size = (500 + 60 * abs(dx), 320 + 50 * abs(dy))
    grown = wait_state(
        session,
        client,
        lambda w: (int(w["width"]), int(w["height"])) == size,
        f"a drag from the {name} handle to resize to {size}",
    )
    x, y, _, _ = rect(grown)
    assert (x, y) == (300 - 60 if dx < 0 else 300, 250 - 50 if dy < 0 else 250), (
        f"the {name} handle moves the edge it is on: {rect(grown)}"
    )


def test_the_pointer_shows_the_resize_cursor_of_the_handle_it_is_over(start):
    session = start()
    client = open_terminal(session, "cursor", at=(300, 250))
    window = window_now(session, client)
    frame = frame_of(session, client)
    handle = frame["handles"][3]
    session.move(int(window["x"] + handle["x"] + 8), int(window["y"] + 100))
    session.wait_until(lambda: status(session)["cursor"] == "e-resize" or None, 5, "the east resize cursor")
    session.move(int(window["x"]) + 200, int(window["y"]) + 100)
    session.wait_until(lambda: status(session)["cursor"] != "e-resize" or None, 5, "the client's cursor back")


def test_a_handle_over_the_window_beside_it_gives_way_and_over_the_desktop_still_resizes(start):
    session = start()
    below = open_terminal(session, "beside", at=(100, 300, 300, 240))
    near = window_now(session, below)
    # The top window starts 10 px right of the other's content: its left handle reaches 10 px over the other window.
    top_client = open_terminal(session, "top", at=(410, 300, 300, 240))
    top = window_now(session, top_client)
    inside = (int(near["x"] + near["width"]) - 6, int(near["y"]) + 120)
    session.click(*inside, settle=0.5)
    assert window_now(session, below).get("focused"), "a press over the neighbour's content is the neighbour's"
    assert rect(window_now(session, top_client)) == rect(top), "and starts no resize of the top window"
    # Raise the top window again, then press in the gap between the two and on the desktop beside it.
    session.click(int(top["x"]) + 150, int(top["y"]) + 100, settle=0.5)
    gap = (int(top["x"]) - 4, int(top["y"]) + 120)
    session.drag(gap, (gap[0] + 40, gap[1]), steps=8)
    resized = wait_state(
        session, top_client, lambda w: w["width"] != 300, "the left handle in the gap to resize the top window"
    )
    assert (resized["x"], resized["width"]) == (top["x"] + 40, 260), (
        f"dragged 40 px right from the left handle: {rect(resized)}"
    )


# ---- the frame follows the window ----------------------------------------------------------------------------------------------


def test_a_window_with_decoration_none_stays_bare(start):
    rule = Block(
        'rule "bare"',
        (("decoration", "none"),),
        children=(Block("match", (("app-id", "bare"),)),),
    )
    session = start(rules=(rule,))
    bare = session.launch(["foot", "-T", "bare", "-a", "bare", "-W", "50x14", "sleep", "600"], title="bare")
    framed = open_terminal(session, "framed")
    time.sleep(1.0)
    frames = status(session)["frames"]
    assert [frame["app_id"] for frame in frames] == [framed.window["app_id"]], "only the other window is framed"
    window = window_now(session, bare)
    shot = session.screenshot("bare")
    assert not close_to(pixel(shot, int(window["x"]) + 12, int(window["y"]) - 10), CHROME["prefer-dark"], 3), (
        "no bar over a bare window"
    )


def test_a_new_title_is_drawn_and_labelled_and_the_bar_keeps_its_places(start):
    session = start()
    script = r"""printf '\033]2;first\007'; sleep 2; printf '\033]2;a much longer second title\007'; sleep 600"""
    client = open_terminal(session, "first", "sh", "-c", script, at=(300, 250))
    window = window_now(session, client)
    session.wait_until(lambda: frame_of(session, client)["title"] == "first" or None, 10, "the first title")
    before = session.screenshot("title-first")
    first = frame_of(session, client)["title_node"]
    session.wait_until(
        lambda: frame_of(session, client)["title"] == "a much longer second title" or None, 15, "the second title"
    )
    time.sleep(0.4)
    after = session.screenshot("title-second")
    second = frame_of(session, client)["title_node"]
    assert second["width"] > first["width"], "the title node is as wide as the title"
    box = (int(window["x"]) + 100, int(window["y"]) - FRAME + 8, int(window["x"]) + 400, int(window["y"]) - FRAME + 40)
    assert not np.array_equal(
        before.pixels[box[1] : box[3], box[0] : box[2]], after.pixels[box[1] : box[3], box[0] : box[2]]
    ), "the new title is drawn"
    # Centred on the bar: the node's middle is the bar's middle.
    assert abs(second["x"] + second["width"] / 2 - 250) <= 1


def test_a_window_that_loses_the_keyboard_draws_its_title_and_glyphs_in_the_muted_ink(start):
    session = start()
    first = open_terminal(session, "one", at=(200, 250, 400, 300))
    window = window_now(session, first)
    focused = session.screenshot("focused")
    open_terminal(session, "two", at=(800, 250, 400, 300))
    session.wait_until(
        lambda: not window_now(session, first).get("focused") or None, 10, "the first window to lose the keyboard"
    )
    time.sleep(0.5)
    unfocused = session.screenshot("unfocused")
    title = frame_of(session, first)["title_node"]
    box = (
        int(window["x"] + title["x"]),
        int(window["y"] - FRAME),
        int(window["x"] + title["x"] + title["width"]),
        int(window["y"] - FRAME + BAR),
    )
    left, top, right, bottom = box
    lit, dim = focused.pixels[top:bottom, left:right].astype(int), unfocused.pixels[top:bottom, left:right].astype(int)
    assert dim.sum() < lit.sum(), "the title is dimmer without the keyboard"
    fill = (int(window["x"]) + 12, int(window["y"]) - FRAME + 20)
    assert pixel(focused, *fill) == pixel(unfocused, *fill), "the fill does not change"
    session.click(int(window["x"]) + 50, int(window["y"]) + 100, settle=0.8)
    again = session.screenshot("focused-again")
    assert np.array_equal(again.pixels[top:bottom, left:right], focused.pixels[top:bottom, left:right]), (
        "a window that has the keyboard again is drawn as it was"
    )


def test_a_close_the_client_refuses_fades_the_window_out_and_brings_it_back(start):
    session = start()
    client = open_terminal(session, "refuse", at=(300, 250))
    window = window_now(session, client)
    frame = frame_of(session, client)
    # A stopped client answers no close request: the window stays, as one that asks "save changes?" does.
    session.run(["kill", "-STOP", str(int(window["pid"]))])
    try:
        session.click(*button_point(window, frame, 2))
        session.wait_until(lambda: frame_of(session, client)["closing"] or None, 5, "the window to start closing")
        # A faded window has opacity 0.0: it is a value, not a missing one.
        session.wait_until(
            lambda: (lambda opacity: opacity is not None and opacity < 0.5 or None)(
                frame_of(session, client)["content"]["opacity"]
            ),
            5,
            "the window to fade out",
        )
        session.wait_until(
            lambda: (
                (
                    not frame_of(session, client)["closing"]
                    and (frame_of(session, client)["content"]["opacity"] or 0) > 0.95
                )
                or None
            ),
            12,
            "the window that refused to close to come back",
        )
        assert any(w["id"] == client.window["id"] for w in session.windows())
    finally:
        session.run(["kill", "-CONT", str(int(window["pid"]))])


def test_resize_reach_sets_how_far_the_handles_reach_and_a_saved_change_moves_them(start):
    session = start()
    client = open_terminal(session, "reach", at=(300, 250))
    window = window_now(session, client)
    assert frame_of(session, client)["handles"][3]["width"] == REACH
    out = (int(window["x"] + window["width"]) + 15, int(window["y"]) + 100)
    session.drag(out, (out[0] + 50, out[1]), steps=8)
    wait_state(session, client, lambda w: w["width"] == 550, "a press 15 px out, inside the reach of 20, to resize")
    config = session.root / "home" / ".config" / "gnoblin" / "config.kdl"
    text = config.read_text()
    config.write_text(text.replace('path "', 'resize-reach 6\n    path "', 1) if "resize-reach" not in text else text)
    session.gnoblinctl("config", "reload")
    session.wait_until(
        lambda: frame_of(session, client)["handles"][3]["width"] == 6 or None, 20, "the handles to be 6 px"
    )
    window = window_now(session, client)
    out = (int(window["x"] + window["width"]) + 15, int(window["y"]) + 100)
    session.drag(out, (out[0] + 50, out[1]), steps=8)
    time.sleep(0.6)
    assert window_now(session, client)["width"] == 550, "a press 15 px out, past a reach of 6, resizes nothing"
    assert "resize-reach" not in session.tail("gnoblin.log", 400)


def test_an_output_scale_of_two_draws_the_frame_again_at_that_scale(start):
    session = start()
    client = open_terminal(session, "scaled", at=(300, 250))
    before = status(session)["painter"]["painted"]
    output = session._objects("output")[0]
    session.gnoblinctl("output", "call", str(output["id"]), "apply", "scale=2")
    session.wait_until(
        lambda: frame_of(session, client)["scale"] == 2.0 or None, 20, "the bar's picture to be at scale 2"
    )
    assert status(session)["painter"]["painted"] > before, "the parts are drawn again for the new scale"
    window = window_now(session, client)
    shot = session.screenshot("scale-2")
    # The screenshot is in output pixels: a logical point (x, y) is (2x, 2y) in it.
    assert close_to(pixel(shot, int(window["x"]) * 2 + 24, (int(window["y"]) - FRAME) * 2 + 40), CHROME["prefer-dark"])


# ---- many windows ----------------------------------------------------------------------------------------------------------


def test_twenty_frames_open_and_resize_inside_the_turn_budget(start, artifact_root):
    """The plugin thread is shared with every other plugin: a callback of this plugin takes at most 5 ms of CPU, picture writes
    apart, and a resize of a window among twenty writes places and draws nothing."""
    session = start(env={"BINGUX_SHELL_TIMING": "1"})
    # The painter draws one of each kind of part when the plugin loads; what the windows draw is counted from there.
    warm = status(session)["painter"]
    clients = []
    for at in range(20):
        name = f"window number {at}: a title of some length"
        clients.append(open_terminal(session, name, size="30x6", at=(200, 200, 700, 300) if at == 10 else None))
    frames = status(session)["frames"]
    assert len(frames) == 20
    now = status(session)["painter"]
    painted = {key: now[key] - warm[key] for key in ("painted", "reused")}
    # 20 titles lit and 19 muted, and the fill and the buttons the load did not draw: the rest of what 20 windows show is reused.
    assert painted["painted"] <= 60, f"twenty windows share their parts: {painted}"
    assert painted["reused"] > painted["painted"], f"most pictures put on a node were drawn already: {painted}"
    log_file = session.log_path("gnoblin.log")
    log = log_file.read_text(errors="replace")
    budget_gate = os.environ.get("BINGUX_BUDGET_GATE") == "1"
    if budget_gate:
        assert "shell: slow turn" not in log and "shell: slow write" not in log, (
            "no callback of the frames went over its budget"
        )
    turns = [line for line in log.splitlines() if "window-frames-turn" in line]
    assert turns, "the turns were logged"

    def field(line: str, key: str) -> int:
        return int(line.split(f"{key}=", 1)[1].split()[0])

    cpu = sorted(field(line, "paint_cpu_us") for line in turns)
    # Resize one of the twenty, opened wide enough that its whole title shows, by a drag of its corner across 300 px of width and
    # 150 of height: one step of the pointer is one new size.
    victim = clients[10]
    window = window_now(session, victim)
    session.click(*bar_point(window, 100, 24), settle=0.3)
    handle = frame_of(session, victim)["handles"][7]
    start_at = (
        int(window["x"] + handle["x"] + handle["width"] / 2),
        int(window["y"] + handle["y"] + handle["height"] / 2),
    )
    time.sleep(1.0)
    mark = log_file.stat().st_size
    session.drag(start_at, (start_at[0] + 300, start_at[1] + 150), steps=25)
    time.sleep(1.0)
    after = log_file.read_bytes()[mark:].decode(errors="replace")
    drag = [line for line in after.splitlines() if "window-frames-turn" in line]
    report = {
        "windows": 20,
        "open_turns": len(turns),
        "open_paint_cpu_us": {"median": cpu[len(cpu) // 2], "p95": cpu[int(len(cpu) * 0.95)], "max": cpu[-1]},
        "painter": painted,
        "resize_turns_that_wrote_a_picture": len(drag),
        "resize_pictures_drawn": sum(field(line, "painted") for line in drag),
    }
    (session.artefacts / "frames-timing.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(report))
    assert report["resize_pictures_drawn"] == 0, f"a resize draws no picture: {report}"
    # CPU time inflates on a busy machine, so the budget is a verdict only on an idle one (docs/desktop-testing.md, "The turn budget").
    assert cpu[len(cpu) // 2] < 2000, f"a typical turn took {cpu[len(cpu) // 2]} us of CPU: {report}"
    if budget_gate:
        assert cpu[-1] < 5000, f"the slowest turn took {cpu[-1]} us of CPU: {report}"
        assert "shell: slow turn" not in after
