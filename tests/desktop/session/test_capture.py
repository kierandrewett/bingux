"""The capture tool plugin in a real Gnoblin session (design/surfaces/capture.md).

Each test starts its own headless Gnoblin with only the `bingux-capture` plugin, the virtual keyboard and the virtual pointer, and a
private preferences file. The selector and the toolbar are read from screenshots (what is shaded, where the border and the toolbar
are) and from the plugin's `capture::status` export (what the tool holds), and what it keeps is read from the preferences file.

A capture is a real one: the plugin starts `bingux-shell-client`, which takes the picture over `ext-image-copy-capture-v1`, and the
saved file is compared with the session's own screenshot (`grim`, which uses the same protocol from outside): the same pixels, to
the byte. The clipboard is read back by `bingux-test-client paste`, and the notification is read off the session bus.

Differences from the QML shell that remain, each with its reason:

* The toolbar's buttons have no tooltips: the shell has no shared tooltip card yet.
* The close button is a card of its own; Tab reaches it after the toolbar's last button, as in the QML.
* The card's corners and outlines are node effects, so their anti-aliasing differs from Qt's by a few levels at the corners.
"""

from __future__ import annotations

import json
import shutil
import subprocess
import time
from pathlib import Path

import numpy as np
import pytest
from bxdesktop import Session, wlinput
from bxdesktop.kdl import Block, SessionConfig, native_plugin

pytestmark = pytest.mark.needs_gnoblin

OUTPUT = (1920, 1080)
REGION = (384, 216, 1152, 540)
CARD = (800, 880, 320, 176)
WHITE = np.array([255, 255, 255])


@pytest.fixture
def capture_binary(plugin_stack):
    binary = plugin_stack.shell_plugin("bingux-shell-capture")
    if binary is None:
        pytest.skip(
            "bingux-shell-capture is not built: `cargo build --manifest-path shell/Cargo.toml` and set BINGUX_SHELL_TARGET"
        )
    return binary


@pytest.fixture(scope="session")
def tools(plugin_stack):
    """The programs a capture runs: the worker, the test client (a window with a text field, a clipboard reader) and the program
    that owns the clipboard. They are in the Cargo target, which a session can read."""
    client = plugin_stack.shell_binary("bingux-shell-client")
    test_client = plugin_stack.shell_binary("bingux-test-client")
    if client is None or test_client is None:
        pytest.skip(
            "bingux-shell-client and bingux-test-client are not built: `cargo build --manifest-path shell/Cargo.toml`"
        )
    clipboard = wlinput.build_image_clipboard(plugin_stack.shell_target / "test-tools")
    return {"client": client, "test_client": test_client, "clipboard": clipboard}


@pytest.fixture
def start(request, plugin_stack, artifact_root, capture_binary, tools, tmp_path):
    sessions: list[Session] = []

    def start(name: str = "", client: str | None = None, reduced: bool = False) -> tuple[Session, Path]:
        config = SessionConfig(
            renderer=request.config.getoption("--renderer"),
            plugins=(native_plugin("bingux-capture", capture_binary),),
            blocks=(Block("appearance", (("reduced-motion", True),)),) if reduced else (),
        )
        label = f"capture-{request.node.name}{name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            env={
                "BINGUX_SHELL_CLIENT": client or str(tools["client"]),
                "BINGUX_IMAGE_CLIPBOARD": str(tools["clipboard"]),
                "BINGUX_CAPTURE_SETTINGS_PATH": "/tmp/capture.ini",
            },
        )
        sessions.append(session)
        session.start()
        session.wait_until(lambda: plugin_state(session) == "running", 30, "the capture plugin to run")
        use_1080p(session)
        return session, session.root / "tmp" / "capture.ini"

    yield start
    for session in sessions:
        session.stop()
        session.assert_ended()


def use_1080p(session: Session) -> None:
    """A headless output is 1024 by 768 until told otherwise; the numbers of the QML's reference are of 1920 by 1080."""
    output = session._objects("output")[0]["id"]
    session.gnoblinctl("output", "call", str(output), "apply", "mode=1920x1080@60.000", "scale=1")
    session.relayout()
    time.sleep(1.0)


def plugin_state(session: Session) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == "bingux-capture"), {}).get("state")


def status(session: Session) -> dict:
    """What `capture::status` answers."""
    answer = session.gnoblinctl("--json", "plugin", "call", "capture::status").strip()

    def find(value):
        if isinstance(value, str):
            try:
                return find(json.loads(value))
            except ValueError:
                return None
        if isinstance(value, dict):
            if "opened" in value:
                return value
            for inner in value.values():
                found = find(inner)
                if found is not None:
                    return found
        return None

    found = find(answer)
    assert found is not None, f"capture::status answered {answer!r}"
    return found


def open_tool(session: Session) -> None:
    session.key("Alt_L", "s", settle=0.3)
    session.wait_until(lambda: status(session)["opened"], 10, "the selector to open")
    session.wait_until(lambda: status(session)["toolbar"] is not None, 10, "the toolbar")
    time.sleep(0.8)


def settle_card(session: Session, width: int | None = None) -> dict:
    """The toolbar once its pages stopped moving."""
    if width is not None:
        session.wait_until(lambda: status(session)["toolbar"]["width"] == width, 10, "the card to reach its size")
    time.sleep(0.5)
    return status(session)["toolbar"]


def pixel(shot, x: int, y: int) -> np.ndarray:
    return shot.pixels[y, x, :3].astype(int)


def test_alt_s_opens_the_selector_with_the_toolbar_and_alt_s_closes_it(request, start):
    session, _ = start()
    blank = session.settled().pixels.copy()
    assert not status(session)["opened"]
    open_tool(session)
    state = status(session)
    assert state["state"] == "selecting" and state["kind"] == "screenshot" and state["target"] == "region"
    assert (state["region"]["x"], state["region"]["y"], state["region"]["width"], state["region"]["height"]) == REGION
    shot = session.screenshot("open")
    flat = request.config.getoption("--renderer") == "software"
    outside = pixel(shot, 60, 60)
    was = blank[60, 60, :3].astype(int)
    if flat:
        # The flat palette's shade is opaque: the colour of black at 53 % over a grey of 0.2, whatever is behind it.
        assert np.abs(outside - 24).max() <= 4, outside
    else:
        # Black at 53 %: what is behind is kept at 47 %.
        assert np.abs(outside - np.round(was * 0.467)).max() <= 6, (outside, was)
    assert np.abs(pixel(shot, 900, 500) - blank[500, 900, :3].astype(int)).max() <= 6, "the region is not shaded"
    assert np.abs(pixel(shot, REGION[0], 400) - WHITE).max() <= 12, (
        "the border is a white line on the region's left edge"
    )
    card = state["toolbar"]
    assert (card["x"], card["y"], card["width"], card["height"]) == CARD
    assert pixel(shot, 810, 900).max() < 90, "the toolbar is a dark card"
    session.key("Alt_L", "s", settle=0.6)
    assert not status(session)["opened"]
    after = session.settled().pixels
    assert np.abs(after.astype(int) - blank.astype(int)).max() <= 6, "the desktop is back as it was"


def test_escape_goes_back_from_the_settings_and_then_closes(start):
    session, _ = start()
    open_tool(session)
    # The settings toggle is the right one of the two 36 px buttons at the end of the second row.
    session.click(1086, 1016)
    session.wait_until(lambda: status(session)["optionsOpen"], 10, "the settings page")
    card = settle_card(session, 360)
    assert card["width"] == 360 and 380 <= card["height"] <= 410, card
    assert card["y"] + card["height"] == 1080 - 24, "the card ends 24 px above the bottom"
    session.screenshot("settings")
    session.key("Escape", settle=0.5)
    state = status(session)
    assert state["opened"] and not state["optionsOpen"], "Escape goes back to the toolbar first"
    settle_card(session, 320)
    session.key("Escape", settle=0.6)
    assert not status(session)["opened"]


def test_the_region_is_drawn_moved_and_resized_with_the_pointer(start):
    session, _ = start()
    open_tool(session)
    session.drag((100, 100), (500, 400))
    time.sleep(0.4)
    region = status(session)["region"]
    assert (region["x"], region["y"], region["width"], region["height"]) == (100, 100, 400, 300), region
    session.drag((300, 250), (350, 280))
    time.sleep(0.4)
    region = status(session)["region"]
    assert (region["x"], region["y"], region["width"], region["height"]) == (150, 130, 400, 300), region
    # The bottom right corner is a handle: it moves only that corner.
    session.drag((550, 430), (600, 480))
    time.sleep(0.4)
    region = status(session)["region"]
    assert (region["x"], region["y"], region["width"], region["height"]) == (150, 130, 450, 350), region
    shot = session.screenshot("moved")
    assert np.abs(pixel(shot, 150, 300) - WHITE).max() <= 12
    session.key("Right", settle=0.3)
    session.key_down("Shift_L")
    session.key_tap("Down")
    session.key_up("Shift_L")
    time.sleep(0.3)
    region = status(session)["region"]
    assert (region["x"], region["y"]) == (151, 140), "the arrows nudge by 1 px, and by 10 with Shift"


def test_a_press_on_the_selector_dims_the_toolbar_and_it_comes_back(start):
    session, _ = start()
    open_tool(session)
    session.move(100, 100)
    session.press(settle=0.5)
    state = status(session)
    assert state["dragging"] and state["dimmed"]
    session.release(settle=0.6)
    state = status(session)
    assert not state["dragging"] and not state["dimmed"]


def test_the_toolbar_is_dragged_by_its_background_and_stays_inside_the_output(start):
    session, _ = start()
    open_tool(session)
    session.drag((960, 1048), (1060, 948))
    time.sleep(0.6)
    card = status(session)["toolbar"]
    assert abs(card["x"] - 900) <= 2 and abs(card["y"] - 780) <= 2, card
    session.drag((1000, 785), (5000, 5000), steps=4)
    time.sleep(0.6)
    card = status(session)["toolbar"]
    assert card["x"] == 1920 - 344 and card["y"] == 1080 - 200, "held 24 px inside the output"


def test_a_choice_of_mode_and_pointer_is_kept_in_the_preferences(start):
    session, settings = start()
    open_tool(session)
    session.click(871, 1016)
    time.sleep(0.5)
    assert status(session)["kind"] == "recording"
    session.click(1046, 1016)
    time.sleep(0.5)
    session.click(960, 936)
    time.sleep(0.5)
    state = status(session)
    assert state["target"] == "screen"
    text = settings.read_text()
    assert "kind=recording" in text and "cursor=true" in text and "target=screen" in text, text
    session.key("Escape", settle=0.5)
    assert not status(session)["opened"]


def test_the_close_button_closes_the_tool(start):
    session, _ = start()
    open_tool(session)
    session.click(CARD[0] + CARD[2], CARD[1])
    time.sleep(0.6)
    assert not status(session)["opened"]


def test_the_window_target_chooses_the_window_under_the_pointer(start):
    session, _ = start()
    client = session.launch(["foot", "-T", "capture-target", "-a", "capture-target"], title="capture-target")
    session.wait_focused(client)
    open_tool(session)
    session.click(1059, 936)
    time.sleep(0.5)
    assert status(session)["target"] == "window"
    window = next(w for w in session.windows() if w.get("title") == "capture-target")
    x = int(window["x"] + window["width"] / 2)
    y = int(window["y"] + window["height"] / 2)
    session.move(x, y, settle=0.5)
    assert status(session)["window"] is not None, "the window under the pointer is chosen"
    shot = session.screenshot("window")
    assert shot.pixels[:, :, :3].max() > 0
    session.key("Tab", settle=0.4)
    assert status(session)["window"] is not None


def window_named(session: Session, title: str) -> dict:
    return next(w for w in session.windows() if w.get("title") == title)


def test_the_hover_pick_follows_the_stacking_order_of_overlapping_windows(start):
    """The window under the pointer is the topmost of the windows there: raising the one underneath puts it first, and raising the
    other puts that one first again (the tree's order, not the order the windows had the keyboard in)."""
    session, _ = start()
    session.place("stack-a", 200, 200, 600, 400)
    session.place("stack-b", 500, 300, 600, 400)
    session.launch(["foot", "-T", "stack-a", "-a", "stack-a"], title="stack-a")
    second = session.launch(["foot", "-T", "stack-b", "-a", "stack-b"], title="stack-b")
    session.wait_focused(second)
    one, two = window_named(session, "stack-a"), window_named(session, "stack-b")
    overlap = (650, 450)  # inside both windows
    assert one["x"] < 650 < one["x"] + one["width"] and two["x"] < 650 < two["x"] + two["width"], (one, two)
    assert one["y"] < 450 < one["y"] + one["height"] and two["y"] < 450 < two["y"] + two["height"], (one, two)

    def raise_window(window: dict, outside: tuple[int, int]) -> None:
        session.click(*outside, settle=0.6)
        session.wait_until(lambda: window_named(session, window["title"]).get("focused"), 10, "the click to focus it")

    def picked_after_raising(window: dict, outside: tuple[int, int]) -> str | None:
        raise_window(window, outside)
        open_tool(session)
        session.click(1059, 936)
        time.sleep(0.5)
        assert status(session)["target"] == "window"
        session.move(*overlap, settle=0.5)
        # The tool names a window by its node's number, which is not the id `gnoblinctl window list` gives: the app id tells them apart.
        picked = status(session)["windowApp"]
        session.key("Escape", settle=0.5)
        return picked

    assert picked_after_raising(one, (250, 250)) == "stack-a", "the window raised last is the one picked"
    assert picked_after_raising(two, (1050, 650)) == "stack-b", "and so is the other once it is raised"


# -- Captures -------------------------------------------------------------------------------------------------------------------

SHOTS = "/tmp/shots"


def configure(session: Session, **changes) -> dict:
    answer = session.gnoblinctl("--json", "plugin", "call", "capture::configure", json.dumps(changes)).strip()
    # The reply's own `error` field, not the word anywhere in it: a status message may say "(os error 2)".
    reply = json.loads(answer)
    body = json.loads(reply["answer"]) if isinstance(reply.get("answer"), str) else reply
    assert not reply.get("error") and not body.get("error"), answer
    return status(session)


def wait_state(session: Session, state: str, timeout: float = 30) -> dict:
    """Waits for the tool's phase; a timeout says what the tool held, so a failed capture shows its reason."""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        now = status(session)
        if now["state"] == state:
            return now
        if now["state"] == "error":
            raise AssertionError(f"the capture failed instead of reaching {state}: {now['result']!r} {now['saved']!r}")
        time.sleep(0.25)
    raise AssertionError(f"the tool did not reach {state} in {timeout:.0f} s: {status(session)}")


def show_pattern(session: Session, tools) -> dict:
    """A window painted with a known picture, and what Gnoblin says of it."""
    client = session.launch([str(tools["test_client"]), "textfield", "/tmp/typed.txt"], title="test-client")
    session.wait_focused(client)
    time.sleep(1.0)
    return next(w for w in session.windows() if w.get("title") == "test-client")


def opened_over_picture(session: Session) -> None:
    session.key("Alt_L", "s", settle=0.3)
    session.wait_until(lambda: status(session)["opened"], 20, "the selector to open")
    session.wait_until(lambda: status(session)["toolbar"] is not None, 10, "the toolbar")
    assert status(session)["picture"], status(session)["message"]
    time.sleep(1.0)


def saved_picture(session: Session, state: dict) -> tuple[Path, np.ndarray]:
    """The file a capture saved (its path is the session's, which is under the session root) and its pixels."""
    from PIL import Image

    path = Path(state["saved"])
    assert path.parent == Path(SHOTS), path
    host = session.root / "tmp" / "shots" / path.name
    assert host.is_file(), host
    return host, np.array(Image.open(host).convert("RGB"))


def notifications(session: Session):
    """Starts a monitor of the session bus; the returned function says what `Notify` calls it saw."""
    client = session.spawn(
        ["stdbuf", "-oL", "dbus-monitor", "--session", "interface='org.freedesktop.Notifications',member='Notify'"],
        name="dbus-monitor",
    )
    time.sleep(0.5)

    def seen() -> str:
        return client.log.read_text(errors="replace") if client.log.exists() else ""

    return seen


def test_a_region_screenshot_is_saved_with_the_pixels_of_the_screen_and_copied_and_announced(start, tools):
    session, _ = start()
    window = show_pattern(session, tools)
    seen = notifications(session)
    x, y = int(window["x"]) + 20, int(window["y"]) + 30
    region = {"x": x, "y": y, "width": 240, "height": 160}
    opened_over_picture(session)
    configure(session, directory=SHOTS, copy=True, region=region)
    time.sleep(0.5)
    session.screenshot("selector")
    session.key("Return", settle=0.5)
    state = wait_state(session, "saved")
    assert state["result"] == "Screenshot saved · Copied to clipboard", state
    file, saved = saved_picture(session, state)
    assert saved.shape == (160, 240, 3), saved.shape
    # The picture is of the screen as it was when the selector opened, and nothing of the selector is in it.
    after = session.capture().pixels
    assert np.array_equal(saved, after[y : y + 160, x : x + 240, :3]), "the saved pixels are the session's own"
    # The clipboard holds the same picture.
    session.run([str(tools["test_client"]), "paste", "image/png", "/tmp/clip.png"], timeout=20)
    from PIL import Image

    clip = np.array(Image.open(session.root / "tmp" / "clip.png").convert("RGB"))
    assert np.array_equal(clip, saved), "the clipboard holds the saved picture"
    session.wait_until(lambda: "Screenshot" in seen(), 10, "the notification")
    assert file.name in seen(), seen()
    assert "Save As" in seen() and "Discard" in seen(), "the notification has the QML's buttons"


def show_expected(window, dx, dy):
    """The test client's pixel at (dx, dy) of its window, as B, G, R reversed to R, G, B."""
    blue = dx * 255 // 400
    green = dy * 255 // 300
    red = (dx * 7 + dy * 3) % 256
    return (red, green, blue)


def test_the_selector_shows_the_frozen_picture_while_the_desktop_changes_under_it(start, tools):
    session, _ = start()
    window = show_pattern(session, tools)
    opened_over_picture(session)
    region = status(session)["region"]
    before = session.capture().pixels.copy()
    # The window goes: the desktop under the selector is empty now, and the selector still shows the window.
    session.close_window(window)
    session.wait_until(
        lambda: not any(w.get("title") == "test-client" for w in session.windows()), 10, "the window to go"
    )
    time.sleep(1.0)
    shot = session.screenshot("frozen")
    x0, y0 = int(region["x"]), int(region["y"])
    w, h = int(region["width"]), int(region["height"])
    inside = (slice(y0 + 2, y0 + h - 2), slice(x0 + 2, x0 + w - 2), slice(0, 3))
    assert np.array_equal(shot.pixels[inside], before[inside]), "inside the region the frozen picture is what it was"
    assert shot.pixels[inside].std() > 1, "and it is the window's pattern, not an empty desktop"


def test_a_screen_screenshot_is_the_whole_output_and_the_jpeg_format_is_honoured(start, tools):
    session, _ = start()
    show_pattern(session, tools)
    configure(session, directory=SHOTS, copy=False, target="screen", format="jpeg", quality="high")
    opened_over_picture(session)
    session.key("Return", settle=0.5)
    state = wait_state(session, "saved")
    assert state["saved"].endswith(".jpg"), state["saved"]
    host = session.root / "tmp" / "shots" / Path(state["saved"]).name
    assert host.read_bytes()[:2] == b"\xff\xd8"
    from PIL import Image

    picture = Image.open(host)
    assert picture.size == (1920, 1080)


def test_a_window_screenshot_is_the_window_and_only_the_window(start, tools):
    session, _ = start()
    window = show_pattern(session, tools)
    configure(session, directory=SHOTS, copy=False, target="window")
    opened_over_picture(session)
    cx, cy = int(window["x"] + window["width"] / 2), int(window["y"] + window["height"] / 2)
    session.move(cx, cy, settle=0.5)
    assert status(session)["window"] is not None
    session.key("Return", settle=0.5)
    state = wait_state(session, "saved")
    _, saved = saved_picture(session, state)
    assert saved.shape[:2] == (int(window["height"]), int(window["width"])), (saved.shape, window)
    after = session.capture().pixels
    wx, wy = int(window["x"]), int(window["y"])
    assert np.array_equal(saved, after[wy : wy + saved.shape[0], wx : wx + saved.shape[1], :3])


def test_a_recording_starts_and_the_shortcut_stops_and_saves_it(start, tools):
    session, _ = start()
    show_pattern(session, tools)
    configure(session, directory="/tmp/clips", kind="recording", target="screen", fps=15, maxHeight=720, copy=False)
    opened_over_picture(session)
    session.key("Return", settle=0.5)
    wait_state(session, "recording", 60)
    time.sleep(2.5)
    session.key("Alt_L", "s", settle=0.3)
    state = wait_state(session, "saved", 60)
    assert state["result"] == "Recording saved"
    name = Path(state["saved"]).name
    video = session.root / "tmp" / "clips" / name
    data = video.read_bytes()
    assert name.endswith(".mp4") and data[4:8] == b"ftyp", "an MP4 file"
    assert len(data) > 2000
    probe = shutil.which("gst-discoverer-1.0")
    if probe:
        done = subprocess.run([probe, str(video)], capture_output=True, text=True, timeout=60)
        assert done.returncode == 0, done.stderr
        assert "h.264" in done.stdout.lower() or "h264" in done.stdout.lower(), done.stdout
        assert "1280" in done.stdout and "720" in done.stdout, done.stdout


def test_a_capture_that_cannot_be_taken_says_why_and_the_tool_goes_back_to_idle(start, tools):
    session, _ = start()
    configure(session, directory="/proc/nowhere", copy=False)
    opened_over_picture(session)
    session.key("Return", settle=0.5)
    state = wait_state(session, "error")
    assert "folder" in state["result"].lower() or "write" in state["result"].lower(), state["result"]
    assert not status(session)["opened"]


def test_a_worker_that_cannot_start_opens_the_selector_over_the_live_desktop_with_the_reason(start):
    session, _ = start(client="/nonexistent/bingux-shell-client")
    session.key("Alt_L", "s", settle=0.3)
    session.wait_until(
        lambda: status(session)["opened"], 10, "the selector to open, not to wait for a worker that never ran"
    )
    state = status(session)
    assert state["state"] == "selecting", state
    assert not state["picture"] and not state["ready"], state
    assert "could not be started" in state["message"], state["message"]
    session.key("Escape", settle=0.5)
    assert not status(session)["opened"]


def test_a_worker_that_dies_during_a_recording_ends_it_with_an_error_and_a_notification(start, tools):
    session, _ = start()
    show_pattern(session, tools)
    seen = notifications(session)
    configure(session, directory="/tmp/clips", kind="recording", target="screen", fps=15, maxHeight=720, copy=False)
    opened_over_picture(session)
    session.key("Return", settle=0.5)
    wait_state(session, "recording", 60)
    # The process name is cut to 15 characters, so the worker is found by its command line; the bracket keeps the pattern from
    # matching the command that carries it.
    session.run(["pkill", "-KILL", "-f", "[b]ingux-shell-client capture"])
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline and status(session)["state"] != "error":
        time.sleep(0.25)
    state = status(session)
    assert state["state"] == "error", state
    assert "stopped unexpectedly" in state["result"], state["result"]
    session.wait_until(lambda: "Capture failed" in seen(), 10, "the notification of the failure")
    assert "stopped unexpectedly" in seen(), seen()
