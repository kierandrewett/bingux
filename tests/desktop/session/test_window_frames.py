"""The window frames of the Bingux shell in a real Gnoblin session (design/surfaces/window-frames.md).

Each test starts its own headless Gnoblin with the `bingux-window-frames` plugin (Gnoblin's bundled `window-frames` is switched off, as in the installed
session, from `gnoblin/bingux.kdl`: two of them would draw two bars). A terminal, foot, asks for a server-side frame, so it gets the plugin's.

The tests press the real virtual pointer, and read what happened from the compositor (the window's place and state) and from the
plugin's own `window-frames::status` (where each node is and what it is labelled, read back from the tree), and from screenshots
for what only pixels show: the colours of the bar in each scheme, the red of the close button under the pointer. They run on
both renderers (`--renderer software` and `gles`).

Differences from the QML shell and from a bingux-ui window that remain, each with its reason:

* The accent does not show in the bar: a header bar has none, so the frame is the same under every accent (tested).
* The bar is bingux-ui's own header bar in a root of its own, so a press on it goes through that root: a press on a window button
  takes the window (keyboard and raise) as a press on the bar does, which the bundled plugin's buttons did not.
"""

from __future__ import annotations

import json
import time

import numpy as np
import pytest
from bxdesktop import Session
from bxdesktop.kdl import Block, SessionConfig, native_plugin

pytestmark = [pytest.mark.needs_gnoblin]

# `Palette::dark().sidebar` and `Palette::light().sidebar` of bingux-ui: the chrome tone a header bar is filled with.
CHROME = {"prefer-dark": (0x2E, 0x2E, 0x32), "prefer-light": (0xEB, 0xEB, 0xED)}
# The room the bar takes above a window's content: `Dim::TitleBar` (32, the slim header) and the hairline of a `Screen` (1). The plugin states no height;
# it reads it from the layout of the bar's root and reports it as `chrome`, which the first test holds to this.
BAR = 32
FRAME = 33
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
        scheme: str | None = "prefer-dark",
        accent: str = "blue",
        blocks: tuple[Block, ...] = (),
        state: tuple[tuple[str, object], ...] = (),
        rules: tuple[Block, ...] = (),
        reach: int | None = None,
        env: dict[str, str] | None = None,
        label: str | None = None,
    ) -> Session:
        settings = {} if reach is None else {"resize_reach": reach}
        plugins = [native_plugin("bingux-window-frames", binary, **settings)]
        if state:
            plugins.append(Block("window-state", state))
        blocks = (*blocks, *((Block("window-rules", children=rules),) if rules else ()))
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
            env={
                **({"BINGUX_COLOR_SCHEME": scheme} if scheme else {}),
                "BINGUX_ACCENT": accent,
                "BINGUX_REDUCED_MOTION": "1",
                **(env or {}),
            },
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


def plugin_answer(session: Session, export: str) -> dict:
    """What the plugin's export `export` answers, as the JSON it holds."""
    answer = session.gnoblinctl("--json", "plugin", "call", export).strip()
    value = json.loads(answer)
    if isinstance(value, dict):
        value = next((inner for inner in value.values() if isinstance(inner, str)), answer)
    return json.loads(value) if isinstance(value, str) else value


def status(session: Session) -> dict:
    """What the plugin reads back: every frame's bar and handles as the compositor holds them, and its buttons as the bar's layout has them."""
    return plugin_answer(session, "window-frames::status")


def frame_of(session: Session, client) -> dict | None:
    return next((frame for frame in status(session)["frames"] if frame["app_id"] == client.window["app_id"]), None)


def history_of(session: Session, client) -> list[dict]:
    """Every state the window of `client` went through as its frame saw it, oldest first: its size, whether it is maximised or
    minimised, and when (`at`, milliseconds since the Unix epoch). A poll of `status` sees the states it lands on, which a busy
    machine decides; this list has all of them, so a motion is read from it after it has ended."""
    frames = plugin_answer(session, "window-frames::history")["frames"]
    return next((frame["states"] for frame in frames if frame["app_id"] == client.window["app_id"]), [])


def placed(frame: dict | None) -> bool:
    """Whether a frame's bar is above its window's content and as tall as its chrome. A bar made while the plugin's fonts were still
    loading has neither until its root has been laid out, which a busy machine can take a while to do."""
    if frame is None or not frame["bar"]:
        return False
    chrome, bar = frame["chrome"], frame["bar"]
    return chrome > 0 and bar["y"] == -chrome and bar["height"] == chrome


def on_the_edges(frame: dict | None, window: dict) -> bool:
    """Whether a frame's right and bottom handles are on the right and bottom edges of `window` as `gnoblinctl window list` has it. The
    compositor puts a handle on the edges of the size its window shows, which is the size the client has drawn: that trails the size
    the plugin wrote until the client has drawn it, so a handle read before then is where the window was."""
    if frame is None or len(frame["handles"]) != 8:
        return False
    bottom, right = frame["handles"][1], frame["handles"][3]
    return bool(right["x"] == window["width"] and bottom["y"] == window["height"])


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
    session.wait_until(lambda: placed(frame_of(session, client)), 60, f"{name} to have a frame")
    session.wait_until(
        lambda: (
            on_the_edges(
                frame_of(session, client), next(w for w in session.windows() if w["id"] == client.window["id"])
            )
            or None
        ),
        60,
        f"{name}'s handles to be on its edges",
    )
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
    the tree), once `check` holds of it. A wait that runs out says where the window was when it last looked."""
    last: list[dict] = []

    def poll() -> dict | None:
        window = window_now(session, client)
        last[:] = [window]
        return window if check(window) else None

    try:
        return session.wait_until(poll, timeout, what)
    except TimeoutError as error:
        seen = (
            f"at {rect(last[0])}, maximised={last[0]['maximised']}, minimised={last[0]['minimised']}"
            if last
            else "nowhere"
        )
        raise TimeoutError(f"{error}; the window was last seen {seen}") from None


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
    assert frame["chrome"] == FRAME, "the room the bar takes is what its root's layout gave the header and its hairline"
    assert frame["bar"]["x"] == 0 and frame["bar"]["y"] == -FRAME and frame["bar"]["height"] == FRAME
    assert frame["bar"]["width"] == 500, "the bar is as wide as the window"
    assert frame["title"] == "bar", "the bar's label is the window's title"
    assert [button["label"] for button in frame["buttons"]] == ["Minimize", "Maximize", "Close"]
    close = frame["buttons"][2]
    # The close circle ends 8 px from the right edge and is centred on the header.
    assert close["x"] + close["width"] == 500 - 8
    assert (close["y"], close["width"], close["height"]) == (4, 24, 24)
    assert len(frame["handles"]) == 8 and all(handle["visible"] for handle in frame["handles"])
    right = frame["handles"][3]
    assert (right["x"], right["y"], right["width"], right["height"]) == (500, -FRAME, REACH, 320 + FRAME)
    # What the layout leaves above the content is the bar and its hairline: the window's content is where we put it, and the
    # bar is drawn in the 33 px above.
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


def ink_extent(shot, window: dict, width: int) -> tuple[int, int] | None:
    """The first and last column, in logical pixels from the window's left edge, that hold ink of the bar's title: pixels that differ
    from the bar's fill between the left margin and the window buttons."""
    top = int(window["y"]) - FRAME
    fill = shot.pixels[top + 20, int(window["x"]) + 12, :3].astype(int)
    zone = shot.pixels[top + 4 : top + BAR - 4, int(window["x"]) + 40 : int(window["x"]) + width - 110, :3].astype(int)
    columns = np.flatnonzero((np.abs(zone - fill).max(axis=2) > 40).any(axis=0))
    if not len(columns):
        return None
    return int(columns[0]) + 40, int(columns[-1]) + 40


def test_a_title_that_fits_the_room_between_the_buttons_is_not_cut_with_an_ellipsis(start):
    """The header bar lays out its own title: one line, an ellipsis only where the title would run under the buttons. A short title
    in a window of 696 px has the same ink, from the same column to the same column, as in a window of 1200 px."""
    session = start()
    wide = {}
    for title in ("alpha", "beta", "alphaTitleThatIsLong"):
        client = open_terminal(session, title, at=(100, 300, 696, 200))
        window = window_now(session, client)
        assert frame_of(session, client)["title"] == title
        assert int(window["width"]) == 696
        time.sleep(0.4)
        wide[title] = (ink_extent(session.screenshot(f"title-{title}"), window, 696), client)
    for title, (extent, client) in wide.items():
        assert extent is not None, f"{title} is drawn"
        assert extent[1] - extent[0] >= 4 * len(title), f"{title} has its letters, not a stub and dots: {extent}"
        assert abs((extent[0] + extent[1]) / 2 - 696 / 2) <= 4, f"{title} is centred on the bar: {extent}"
    # The same titles with room to spare: the ink is the same width, so none was cut.
    session2 = start(label="wide-titles")
    for title, (extent, _) in wide.items():
        client = open_terminal(session2, title, at=(100, 300, 1200, 200))
        window = window_now(session2, client)
        time.sleep(0.4)
        roomy = ink_extent(session2.screenshot(f"roomy-{title}"), window, 1200)
        assert roomy is not None
        assert roomy[1] - roomy[0] == extent[1] - extent[0], (
            f"{title}: the title is as wide in a 696 px window as in a 1200 px one ({extent} and {roomy})"
        )


def test_the_buttons_are_visible_from_the_first_frame_when_the_config_and_gsettings_disagree_on_the_scheme(start):
    """The compositor's config says dark and the GNOME key says `default`; no pin. Every glyph is drawn in the ink of the bar's own
    scheme, on the focused window and on the one that is not, from the first frame, and a live switch there and back draws nothing
    different."""
    config = Block("appearance", (("color-scheme", "prefer-dark"),))
    session = start(scheme=None, blocks=(config,))
    session.run(["gsettings", "set", "org.gnome.desktop.interface", "color-scheme", "'default'"])
    first = open_terminal(session, "one", at=(20, 300, 480, 250))
    second = open_terminal(session, "two", at=(520, 300, 480, 250))
    time.sleep(0.8)

    def read(shot) -> list[tuple[int, int]]:
        """For each window, how far its buttons' ink is from its bar's fill (the largest channel difference), and the fill's lightness."""
        rows = []
        for client in (first, second):
            window = window_now(session, client)
            frame = frame_of(session, client)
            fill = shot.pixels[int(window["y"]) - FRAME + 20, int(window["x"]) + 12, :3].astype(int)
            ink = 0
            for at in range(3):
                x, y = button_point(window, frame, at)
                box = shot.pixels[y - 8 : y + 8, x - 8 : x + 8, :3].astype(int)
                ink = max(ink, int(np.abs(box - fill).max()))
            rows.append((ink, int(fill.sum() // 3)))
        return rows

    before = session.screenshot("first-frames")
    for ink, _ in read(before):
        assert ink > 60, f"the glyphs show against the bar's fill: {read(before)}"
    fills = {fill // 128 for _, fill in read(before)}
    assert len(fills) == 1, f"both bars are in the same scheme: {read(before)}"
    for value in ("'prefer-dark'", "'default'"):
        session.run(["gsettings", "set", "org.gnome.desktop.interface", "color-scheme", value])
        time.sleep(0.8)
    after = session.screenshot("after-live-switch")
    assert read(after) == read(before), (
        "a live switch there and back changes nothing: the first frame had the right scheme"
    )
    for client in (first, second):
        window = window_now(session, client)
        box = (int(window["y"]) - FRAME, int(window["y"]), int(window["x"]), int(window["x"]) + 480)
        assert np.array_equal(
            before.pixels[box[0] : box[1], box[2] : box[3]], after.pixels[box[0] : box[1], box[2] : box[3]]
        ), "and the bar is the same pixels"


# ---- the pointer on the bar --------------------------------------------------------------------------------------------------


def test_a_press_and_drag_on_the_bar_moves_the_window_by_as_far_as_the_pointer_went(start):
    session = start()
    client = open_terminal(session, "drag", at=(300, 250))
    window = window_now(session, client)
    start_at = bar_point(window, 120, 24)
    session.drag(start_at, (start_at[0] + 140, start_at[1] + 90), steps=10)
    # The window follows the pointer through the compositor's turns, which a busy machine runs late: when the test has let go
    # of the button the last motions may still be on their way, so the wait is for the place the whole drag leads to and not
    # for the first sign of a move.
    moved = wait_state(
        session,
        client,
        lambda w: abs(w["x"] - 440) <= 2 and abs(w["y"] - 340) <= 2,
        "the window to follow the pointer's 140 and 90 to (440, 340)",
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
    assert frame["buttons"][1]["label"] == "Restore", "its maximise button is the restore button"
    assert all(not handle["visible"] for handle in frame["handles"]), "a maximised window has no handles"
    x, y = bar_point(maximised, 150, 24)
    session.click(x, y, settle=0.05)
    session.click(settle=0.5)
    restored = wait_state(session, client, lambda w: not w.get("maximised"), "the window to be restored")
    assert rect(restored)[2:] == (500, 320), f"back at its size, {rect(restored)}"
    assert frame_of(session, client)["buttons"][1]["label"] == "Maximize"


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
    assert frame["buttons"][1]["label"] == "Restore"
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
    over = session.wait_until(
        lambda: (lambda shot: shot if pixel(shot, x, y - 9) != pixel(rest, x, y - 9) else None)(
            session.screenshot("over")
        ),
        5,
        "the close button to be hovered",
    )
    session.press()
    held = session.wait_until(
        lambda: (lambda shot: shot if pixel(shot, x, y - 9) != pixel(over, x, y - 9) else None)(
            session.screenshot("held")
        ),
        5,
        "the close button to be pressed",
    )
    # Under the pointer the close circle is a danger fill, darker while held.
    r, g, b = pixel(over, x, y - 9)
    assert r > g + 40 and r > b + 40, f"the close button lights red under the pointer: {(r, g, b)}"
    assert pixel(held, x, y - 9) != pixel(over, x, y - 9), "holding the button down draws another"
    # Let go away from the button: nothing is closed.
    session.move(x - 200, y + 150, settle=0.2)
    session.release()
    time.sleep(0.6)
    assert any(w["id"] == client.window["id"] for w in session.windows()), "a release off the button does not close"
    gone = session.screenshot("gone")
    assert pixel(gone, x, y - 9) == pixel(rest, x, y - 9), "the pointer gone, the button is drawn at rest"


# ---- the resize handles ----------------------------------------------------------------------------------------------------


HANDLES = ["top", "bottom", "left", "right", "top-left", "top-right", "bottom-left", "bottom-right"]
CURSORS = ["n-resize", "s-resize", "w-resize", "e-resize", "nw-resize", "ne-resize", "sw-resize", "se-resize"]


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


def test_a_handle_over_the_window_beside_it_resizes_as_it_does_in_the_gap_and_over_the_desktop(start):
    session = start()
    below = open_terminal(session, "beside", at=(100, 300, 300, 240))
    near = window_now(session, below)
    # The top window starts 10 px right of the other's content: its left handle reaches 10 px over the other window, which is behind.
    top_client = open_terminal(session, "top", at=(410, 300, 300, 240))
    top = window_now(session, top_client)
    inside = (int(near["x"] + near["width"]) - 6, int(near["y"]) + 120)
    session.drag(inside, (inside[0] + 40, inside[1]), steps=8)
    resized = wait_state(
        session,
        top_client,
        lambda w: w["width"] != 300,
        "the left handle over the window beside it to resize the top window",
    )
    assert (resized["x"], resized["width"]) == (top["x"] + 40, 260), (
        f"dragged 40 px right from the left handle: {rect(resized)}"
    )
    assert rect(window_now(session, below)) == rect(near), "the window beside it is not touched"
    assert not window_now(session, below).get("focused"), "and does not take the press"
    # In the gap between the two, a press is the handle's as well.
    gap = (int(resized["x"]) - 4, int(resized["y"]) + 120)
    session.drag(gap, (gap[0] - 40, gap[1]), steps=8)
    wait_state(
        session, top_client, lambda w: w["width"] == 300, "the left handle in the gap to widen the top window again"
    )


def screen_room(session: Session) -> tuple[int, int]:
    """The size of the screen the windows of a handle test are placed on."""
    _, _, width, height = session.size
    assert width >= 1000 and height >= 640, (
        f"the handle tests need a screen of 1000 x 640 or more, not {width} x {height}"
    )
    return width, height


def test_every_handle_of_a_window_in_front_of_a_large_window_takes_the_pointer_and_resizes(start):
    """With a large window behind, the front window's resize edges did nothing, because a handle gave way to any window under it.
    Each of the eight handles lies over the window behind; the pointer comes from that window onto the handle, shows the handle's
    cursor, and a press and drag there resizes the front window from that side or corner."""
    session = start()
    width, height = screen_room(session)
    back = open_terminal(session, "back", at=(20, 70, width - 40, height - 110))
    behind = rect(window_now(session, back))
    front = open_terminal(session, "front", at=(width // 2 - 200, height // 2 - 110, 400, 240))
    away = (behind[0] + 80, behind[1] + 80)
    failed: list[str] = []
    for which, name in enumerate(HANDLES):
        now = window_now(session, front)
        handle = frame_of(session, front)["handles"][which]
        at = (
            int(now["x"] + handle["x"] + handle["width"] / 2),
            int(now["y"] + handle["y"] + handle["height"] / 2),
        )
        assert behind[0] < at[0] < behind[0] + behind[2] and behind[1] < at[1] < behind[1] + behind[3], (
            f"the {name} handle lies over the window behind: {at} in {behind}"
        )
        # The pointer comes from the window behind, so that window has it before it reaches the handle.
        session.move(*away)
        session.move(*at)
        try:
            session.wait_until(
                lambda: status(session)["cursor"] == CURSORS[which] or None,
                3,
                f"the {CURSORS[which]} cursor on the {name} handle",
            )
        except TimeoutError:
            failed.append(f"{name}: the cursor over the handle is {status(session)['cursor']!r}")
        dx = -1 if "left" in name else 1 if "right" in name else 0
        dy = -1 if "top" in name else 1 if "bottom" in name else 0
        session.drag(at, (at[0] + 30 * dx, at[1] + 24 * dy), steps=6)
        size = (int(now["width"]) + 30 * abs(dx), int(now["height"]) + 24 * abs(dy))
        try:
            wait_state(
                session,
                front,
                lambda w: (int(w["width"]), int(w["height"])) == size,
                f"the {name} handle to resize to {size}",
                4,
            )
        except TimeoutError:
            failed.append(f"{name}: the drag left the window at {rect(window_now(session, front))}, not {size}")
    assert not failed, "the handles over the window behind did not take the pointer:\n" + "\n".join(failed)
    assert rect(window_now(session, back)) == behind, "the window behind was not moved or resized by those drags"


def test_a_handle_takes_the_pointer_neither_past_its_reach_nor_under_a_window_in_front_of_it(start):
    """The handle is the front window's, not a claim on the whole screen: 26 px outside the right edge (the reach is 20) the window
    behind has the pointer, and where a window in front of the framed one covers the handle that window has it. Raise the framed
    window and its handle is over that window, and wins."""
    session = start()
    width, height = screen_room(session)
    back = open_terminal(session, "back", at=(20, 70, width - 40, height - 110))
    behind = rect(window_now(session, back))
    cx, cy, cw, ch = width // 2 - 200, height // 2 - 110, 400, 240
    middle = open_terminal(session, "middle", at=(cx, cy, cw, ch))
    # The window in front starts 10 px right of the middle one's right edge and lies on its lower half: its content covers the
    # handle's outer 10 px there, and its own left handle reaches over the middle window's content, not past it.
    front = open_terminal(session, "over", at=(cx + cw + 10, cy + 100, 300, 120))
    covered = (cx + cw + 14, cy + 160)
    past = (cx + cw + REACH + 6, cy + 30)
    over = rect(window_now(session, front))
    own = rect(window_now(session, middle))
    away = (behind[0] + 80, behind[1] + 80)

    session.move(*away)
    session.move(*covered)
    time.sleep(0.4)
    assert "resize" not in status(session)["cursor"], (
        "where a window in front covers the handle, the pointer is that window's"
    )
    session.drag(covered, (covered[0] + 40, covered[1]), steps=6)
    assert rect(window_now(session, middle)) == own, (
        "a drag that starts on the window in front does not resize the window under it"
    )
    assert rect(window_now(session, front)) == over

    session.move(*away)
    session.move(*past)
    time.sleep(0.4)
    assert "resize" not in status(session)["cursor"], (
        "26 px out is past the reach of 20: the window behind has the pointer"
    )

    # Raise the middle window: now its handle is over the window that was in front of it.
    session.click(cx + 150, cy + 100, settle=0.5)
    session.move(*away)
    session.move(*covered)
    session.wait_until(
        lambda: status(session)["cursor"] == "e-resize" or None,
        3,
        "the raised window's right handle over the other window",
    )
    session.drag(covered, (covered[0] + 40, covered[1]), steps=6)
    wait_state(session, middle, lambda w: int(w["width"]) == cw + 40, "the raised window's handle to resize it", 4)
    assert rect(window_now(session, front)) == over, "the window it was over is not moved by the drag"

    # Past the reach a press is still the window behind's, which takes the keyboard.
    session.click(cx + cw + 40 + REACH + 6, cy + 30, settle=0.5)
    assert window_now(session, middle)["width"] == cw + 40, "a press past the reach resizes nothing"
    assert window_now(session, back).get("focused"), "and goes to the window behind"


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
    script = r"""printf '\033]2;first\007'; sleep 12; printf '\033]2;a much longer second title\007'; sleep 600"""
    client = open_terminal(session, "first", "sh", "-c", script, at=(300, 250))
    window = window_now(session, client)
    session.wait_until(lambda: frame_of(session, client)["title"] == "first" or None, 10, "the first title")
    before = session.screenshot("title-first")
    buttons = frame_of(session, client)["buttons"]
    session.wait_until(
        lambda: frame_of(session, client)["title"] == "a much longer second title" or None, 30, "the second title"
    )
    time.sleep(0.4)
    after = session.screenshot("title-second")
    assert frame_of(session, client)["buttons"] == buttons, "the buttons stay where they are"
    box = (int(window["x"]) + 100, int(window["y"]) - FRAME + 8, int(window["x"]) + 400, int(window["y"]) - FRAME + 40)
    assert not np.array_equal(
        before.pixels[box[1] : box[3], box[0] : box[2]], after.pixels[box[1] : box[3], box[0] : box[2]]
    ), "the new title is drawn"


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
    # The title is centred on the bar, clear of the buttons at the right.
    box = (
        int(window["x"] + 150),
        int(window["y"] - FRAME),
        int(window["x"] + 250),
        int(window["y"] - FRAME + BAR),
    )
    left, top, right, bottom = box
    lit, dim = focused.pixels[top:bottom, left:right].astype(int), unfocused.pixels[top:bottom, left:right].astype(int)
    assert not np.array_equal(dim, lit), "the title is drawn differently without the keyboard"
    assert (
        abs(dim - int(pixel(focused, int(window["x"]) + 12, int(window["y"]) - FRAME + 20)[0])).sum()
        < abs(lit - int(pixel(focused, int(window["x"]) + 12, int(window["y"]) - FRAME + 20)[0])).sum()
    ), "and it is dimmer: closer to the bar's tone"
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
    # The output is 1024 x 768 pixels, 512 x 384 logical px at scale 2: the window and its close button are inside that.
    client = open_terminal(session, "scaled", at=(20, 100, 300, 200))
    output = session._objects("output")[0]
    session.gnoblinctl("output", "call", str(output["id"]), "apply", "scale=2")
    session.wait_until(
        lambda: frame_of(session, client)["scale"] == 2.0 or None, 20, "the bar's picture to be at scale 2"
    )
    # The virtual pointer measures against the new layout: it moves in logical pixels.
    session.relayout()
    time.sleep(0.6)
    window = window_now(session, client)
    shot = session.screenshot("scale-2")
    # The screenshot is in output pixels: a logical point (x, y) is (2x, 2y) in it.
    assert close_to(pixel(shot, int(window["x"]) * 2 + 24, (int(window["y"]) - FRAME) * 2 + 40), CHROME["prefer-dark"])
    close = frame_of(session, client)["buttons"][2]
    x, y = button_point(window, frame_of(session, client), 2)
    session.move(x, y)
    time.sleep(0.5)
    shot = session.screenshot("scale-2-hover")
    r, g, b = pixel(shot, x * 2, y * 2 - 18)
    assert r > g + 40 and r > b + 40, f"the close button lights red at scale 2: {(r, g, b)} ({close})"


# ---- many windows ----------------------------------------------------------------------------------------------------------


def test_twenty_frames_open_and_resize_inside_the_turn_budget(start, artifact_root):
    """The plugin thread is shared with every other plugin: a turn of this plugin takes at most 5 ms of CPU, picture writes apart.
    The bars are painted in the shell host's turns (`shell-turn` lines), the rest in the plugin's own callbacks
    (`window-frames-turn` lines); both are held to the budget, and a resize of one window among twenty paints that window's bar only."""
    session = start(env={"BINGUX_SHELL_TIMING": "1"})
    clients = []
    for at in range(20):
        name = f"window number {at}: a title of some length"
        clients.append(open_terminal(session, name, size="30x6", at=(200, 200, 700, 300) if at == 10 else None))
    frames = status(session)["frames"]
    assert len(frames) == 20
    assert {frame["chrome"] for frame in frames} == {FRAME}, "twenty roots, one height: the layout's"
    log_file = session.log_path("gnoblin.log")
    log = log_file.read_text(errors="replace")

    def field(line: str, key: str) -> int:
        return int(line.split(f"{key}=", 1)[1].split()[0])

    def paint_cpu(line: str) -> int:
        return field(line, "cpu_us") - (field(line, "write_cpu_us") if "write_cpu_us=" in line else 0)

    painting = [line for line in log.splitlines() if "shell-turn " in line and field(line, "painted") > 0]
    callbacks = [line for line in log.splitlines() if "window-frames-turn" in line]
    assert painting and callbacks, "the turns were logged"
    cpu = sorted(paint_cpu(line) for line in painting + callbacks)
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
    drag = [line for line in after.splitlines() if "shell-turn " in line and field(line, "painted") > 0]
    report = {
        "windows": 20,
        "open_turns": len(painting) + len(callbacks),
        "open_paint_cpu_us": {"median": cpu[len(cpu) // 2], "p95": cpu[int(len(cpu) * 0.95)], "max": cpu[-1]},
        "resize_turns_that_painted": len(drag),
        "resize_most_bars_in_a_turn": max((field(line, "painted") for line in drag), default=0),
        "resize_slowest_paint_cpu_us": max((paint_cpu(line) for line in drag), default=0),
    }
    (session.artefacts / "frames-timing.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(report))
    assert drag, f"a resize paints the bar: {report}"
    assert report["resize_most_bars_in_a_turn"] == 1, (
        f"a resize of one window repaints that window's bar only: {report}"
    )
    assert cpu[len(cpu) // 2] < 2000, f"a typical turn took {cpu[len(cpu) // 2]} us of CPU: {report}"
    # The slowest turn is a verdict on a machine that does not take CPU time from running threads; on one that does, the judge reads
    # the stalls off the canary (docs/desktop-testing.md, "The turn budget"). It covers the opening of the twenty windows and the resize.
    session.judge_turns().assert_ok()
