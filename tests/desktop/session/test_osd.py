"""The OSD plugin in a real Gnoblin session (design/surfaces/osd.md).

Each test starts its own headless Gnoblin with only the `osd` plugin and the virtual keyboard and pointer. What it checks is read
from screenshots: the card appears at the bottom centre at the right size for the output's scale, shows what a record says, goes
after its time, lets a click through, and is on every output.

The producer is synthetic: the session has no PipeWire, so the audio service has nothing to report. A card is asked for through
the plugin's export (`gnoblinctl plugin call osd::show ICON LABEL LEVEL MAX`), which is the same path a brightness producer or a
`call` shortcut takes. What the audio service turns into a record is covered by the plugin's unit tests (`audio.rs`); the glue to
the service itself needs a session with PipeWire and is not covered here.

Motion is the compositor's, so it is only seen with a renderer that draws it: the motion tests need `--renderer gles`. The
software renderer has no program effects, which the plugin takes (as the QML takes software rendering) for reduced motion and the
flat palette.

Differences from the QML shell that remain, each with its reason:

* The card is a buffer node of its own size, not a window of the whole output: the shell does not need a transparent output-sized
  buffer to place a card, so no frame carries one.
* The dock and sidebar are not plugins yet, so the card sits at the default 120 px from the bottom edge whatever the dock does.
* The outlines are node effects drawn by the compositor, so their anti-aliasing differs from Qt's by a few levels at the corners.
* The card has no backdrop blur, as in the QML.
* The accent and the colour scheme are read once, from the shell's defaults and the `BINGUX_COLOR_SCHEME` and `BINGUX_ACCENT` pins;
  the QML followed GNOME's settings live. Under `prefer-dark` the accent is the QML's (#619FEA). Under `default` and `prefer-light`
  bingux-ui draws a light card with a darker blue, where the QML stays dark with #3584E4: a decision of the desktop tokens, not of this surface.
* Text is drawn in greyscale by Skia where Qt used LCD sub-pixel anti-aliasing, so a pair of shots differs in the colour fringes of
  every glyph and the strokes read a little lighter.
"""

from __future__ import annotations

import shutil
import time

import numpy as np
import pytest
from bxdesktop import Session
from bxdesktop.kdl import SessionConfig, native_plugin
from PIL import Image

pytestmark = pytest.mark.needs_gnoblin

CARD = (360, 100)
BOTTOM_GAP = 120


@pytest.fixture
def osd_binary(plugin_stack):
    binary = plugin_stack.shell_plugin("bingux-shell-osd")
    if binary is None:
        pytest.skip(
            "bingux-shell-osd is not built: `cargo build --manifest-path shell/Cargo.toml` and set BINGUX_SHELL_TARGET"
        )
    return binary


@pytest.fixture
def start(request, plugin_stack, artifact_root, osd_binary):
    sessions: list[Session] = []

    def start(env: dict[str, str] | None = None, name: str = "", **settings) -> Session:
        config = SessionConfig(
            renderer=request.config.getoption("--renderer"),
            plugins=(native_plugin("osd", osd_binary, **settings),),
        )
        label = f"osd-{request.node.name}{name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            env=env or {},
        )
        sessions.append(session)
        session.start()
        session.wait_until(lambda: plugin_state(session) == "running", 30, "the osd plugin to run")
        return session

    yield start
    for session in sessions:
        session.stop()
        session.assert_ended()


def plugin_state(session: Session) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == "osd"), {}).get("state")


def show(session: Session, icon: str, label: str = "", *numbers: float) -> None:
    """Asks the plugin for a card, as any other plugin or a shortcut does."""
    session.gnoblinctl("plugin", "call", "osd::show", icon, label, *(str(number) for number in numbers))


def changed_box(before: np.ndarray, after: np.ndarray, tolerance: int = 6) -> tuple[int, int, int, int] | None:
    """The bounding box (x0, y0, x1, y1) of what differs between two screenshots, or None."""
    difference = np.abs(before[..., :3].astype(np.int16) - after[..., :3].astype(np.int16)).max(axis=-1) > tolerance
    rows, columns = np.where(difference)
    if rows.size == 0:
        return None
    return int(columns.min()), int(rows.min()), int(columns.max()) + 1, int(rows.max()) + 1


def set_scale(session: Session, scale: float) -> None:
    output = session._objects("output")[0]["id"]
    session.gnoblinctl("output", "call", str(output), "apply", f"scale={scale}")
    session.relayout()
    time.sleep(1.0)


def card_box(
    session: Session,
    blank: np.ndarray,
    icon: str = "audio-volume-medium-symbolic",
    label: str = "Speakers",
    *numbers: float,
):
    show(session, icon, label, *numbers)
    time.sleep(0.5)
    shot = session.capture()
    return shot, changed_box(blank, shot.pixels)


def seconds_to_the_card(session: Session, blank: np.ndarray, *card) -> float:
    """From asking for a card to the first frame that shows any of it.

    The frames come from one grim loop inside the session, started before the call, so the resolution is what grim manages
    (a grim started from outside for each frame takes longer than the card's whole entrance on a busy machine). Each frame is
    named with the time its capture started, as the reference session's bursts are.
    """
    staged = session.root / "tmp" / "latency"
    shutil.rmtree(staged, ignore_errors=True)
    staged.mkdir(parents=True)
    loop = session.spawn(
        [
            "sh",
            "-c",
            "i=0; while [ $i -lt 30 ]; do i=$((i+1)); grim /tmp/latency/$(printf %03d $i)_$(date +%s%3N).png; done",
        ],
        name="latency",
    )
    time.sleep(0.3)
    asked = time.time()
    show(session, *card)
    loop.process.wait(timeout=120)
    for frame in sorted(staged.glob("*.png")):
        seen = int(frame.stem.split("_")[1]) / 1000
        if seen >= asked and changed_box(blank, np.asarray(Image.open(frame).convert("RGB"))) is not None:
            return seen - asked
    raise AssertionError("no frame shows the card")


def test_the_first_card_after_a_cold_start_is_as_quick_as_the_next(start):
    """The first card builds nothing the second does not: the host prepares the thread's fonts before any card is asked for."""
    session = start()
    blank = session.settled().pixels.copy()
    first = seconds_to_the_card(session, blank, "audio-volume-medium-symbolic", "Speakers", 0.63, 1.0)
    session.wait_until(
        lambda: changed_box(blank, session.capture().pixels) is None, 8, "the first card to go", interval=0.3
    )
    time.sleep(1.0)
    second = seconds_to_the_card(session, blank, "audio-volume-medium-symbolic", "Speakers", 0.4, 1.0)
    print(f"first card {first:.2f} s, second card {second:.2f} s after the call")
    assert first <= second + 0.75, f"the first card took {first:.2f} s, the second {second:.2f} s"


def test_a_volume_card_appears_at_the_bottom_centre_and_goes(start):
    session = start()
    blank = session.settled().pixels.copy()
    _, _, width, height = session.size
    shot, box = card_box(session, blank, "audio-volume-medium-symbolic", "Speakers", 0.63, 1.0)
    session.screenshot("volume")
    assert box is not None, "a card was drawn"
    x0, y0, x1, y1 = box
    # The 1 px outer stroke is part of what changed: the card is 360 by 100 with it inside.
    assert abs((x1 - x0) - (CARD[0] + 2)) <= 3, box
    assert abs((y1 - y0) - (CARD[1] + 2)) <= 3, box
    assert abs((x0 + x1) / 2 - width / 2) <= 2, "centred"
    assert abs(y1 - (height - BOTTOM_GAP)) <= 2, f"{BOTTOM_GAP} px up from the bottom: {box}"
    # It is gone 1.5 s + 180 ms later.
    session.wait_until(lambda: changed_box(blank, session.capture().pixels) is None, 6, "the card to go", interval=0.3)
    session.log_report().assert_clean()


def test_the_bar_is_filled_to_the_level_in_the_accent(start):
    session = start()
    blank = session.settled().pixels.copy()
    shot, box = card_box(session, blank, "audio-volume-medium-symbolic", "Speakers", 0.5, 1.0)
    x0, y0, x1, y1 = box
    # The track is 328 px wide at 16 px in and 8 px tall, 76 px down: half of it is the fill.
    row = shot.pixels[y0 + 1 + 80, x0 + 1 + 16 : x0 + 1 + 16 + 328, :3].astype(int)
    left, right = row[40], row[-40]
    assert np.abs(left - right).max() > 30, "the fill and the track differ"
    fill = row[:, 2] > row[:, 0] + 40
    assert abs(fill.sum() - 164) <= 6, f"{fill.sum()} px of 328 are filled"


def test_the_bar_is_the_dark_schemes_accent(start):
    """`Theme.accent` under `prefer-dark`: blue lightened 22% towards white, #619FEA, which the QML shell draws as well."""
    session = start(env={"BINGUX_COLOR_SCHEME": "prefer-dark"})
    blank = session.settled().pixels.copy()
    shot, box = card_box(session, blank, "audio-volume-medium-symbolic", "Speakers", 0.5, 1.0)
    x0, y0, _, _ = box
    fill = shot.pixels[y0 + 1 + 80, x0 + 1 + 100, :3].astype(int)
    assert np.abs(fill - (97, 159, 234)).max() <= 3, f"the fill is {tuple(fill)}"


def test_a_status_card_has_no_bar_and_a_muted_card_has_a_dim_icon(start):
    session = start()
    blank = session.settled().pixels.copy()
    shot, box = card_box(session, blank, "display-brightness-symbolic", "")
    x0, y0, x1, y1 = box
    track = shot.pixels[y0 + 1 + 80, x0 + 1 + 20 : x0 + 1 + 340, :3].astype(int)
    assert np.abs(track - track[0]).max() <= 4, "no track on a status card"
    session.screenshot("status")
    time.sleep(2.0)
    show(session, "audio-volume-muted-symbolic", "Speakers", 0.0, 1.0)
    time.sleep(0.5)
    muted = session.capture()
    tile = muted.pixels[y0 + 1 + 28 : y0 + 1 + 52, x0 + 1 + 28 : x0 + 1 + 52, :3].astype(int)
    assert tile.max() > 140 and not (tile[..., 2] - tile[..., 0] > 60).any(), "the muted icon is grey, not the accent"
    session.screenshot("muted")


@pytest.mark.parametrize("scale", [1.25, 1.5, 2.0])
def test_the_card_is_360_by_100_logical_pixels_at_every_scale(start, scale):
    session = start(name=f"-{scale}")
    set_scale(session, scale)
    blank = session.settled().pixels.copy()
    _, box = card_box(session, blank, "audio-volume-high-symbolic", "Speakers", 0.8, 1.0)
    session.screenshot(f"scale-{scale}")
    assert box is not None
    x0, y0, x1, y1 = box
    assert abs((x1 - x0) - (CARD[0] * scale + 2)) <= 4, (box, scale)
    assert abs((y1 - y0) - (CARD[1] * scale + 2)) <= 4, (box, scale)


def test_a_click_on_the_card_goes_through_it(start):
    session = start()
    blank = session.settled().pixels.copy()
    _, _, width, height = session.size
    card_box(session, blank, "audio-volume-high-symbolic", "Speakers", 0.8, 1.0)
    cx, cy = width // 2, height - BOTTOM_GAP - CARD[1] // 2
    session.move(cx, cy)
    session.click(cx, cy)
    # Nothing takes the click or the keyboard: the plugin's node is not the focus and no window appeared.
    assert session.windows() == []
    session.log_report().assert_clean()


def test_a_second_record_replaces_the_first_and_restarts_the_clock(start):
    session = start()
    blank = session.settled().pixels.copy()
    show(session, "audio-volume-low-symbolic", "Speakers", 0.2, 1.0)
    time.sleep(1.0)
    show(session, "audio-volume-high-symbolic", "Speakers", 0.9, 1.0)
    time.sleep(1.0)
    assert changed_box(blank, session.capture().pixels) is not None, (
        "1.0 s after the second record the card is still up"
    )
    session.wait_until(lambda: changed_box(blank, session.capture().pixels) is None, 6, "the card to go", interval=0.3)


def fill_pixels(shot, box) -> int:
    """How many of the bar track's 328 px are drawn in the accent, read from the middle of the track."""
    x0, y0, _, _ = box
    row = shot.pixels[y0 + 1 + 80, x0 + 1 + 16 : x0 + 1 + 16 + 328, :3].astype(int)
    return int((row[:, 2] > row[:, 0] + 40).sum())


def test_one_card_on_show_follows_every_reading_it_is_given(start):
    """Volume up in steps, then muted, then the microphone, each asked for while the card of the one before is still up.

    The card is one card throughout (the clock restarts, nothing leaves), so the bar and the count have to move from the old
    reading to the new one. The bar's fill is measured after its 120 ms slide; the screenshots are for the eye (the count is
    text, and is looked at in them).
    """
    session = start()
    blank = session.settled().pixels.copy()
    steps = [
        ("audio-volume-low-symbolic", "Speakers", 0.2),
        ("audio-volume-low-symbolic", "Speakers", 0.35),
        ("audio-volume-medium-symbolic", "Speakers", 0.5),
        ("audio-volume-medium-symbolic", "Speakers", 0.65),
        ("audio-volume-high-symbolic", "Speakers", 0.8),
        ("audio-volume-muted-symbolic", "Speakers", 0.0),
        ("microphone-sensitivity-medium-symbolic", "Microphone", 0.63),
    ]
    box = None
    for index, (icon, label, level) in enumerate(steps):
        show(session, icon, label, level, 1.0)
        time.sleep(0.6)
        shot = session.capture()
        box = changed_box(blank, shot.pixels)
        assert box is not None, f"step {index}: the card is still up"
        session.screenshot(f"reading-{index}-{int(level * 100)}")
        filled = fill_pixels(shot, box)
        assert abs(filled - level * 328) <= 8, f"step {index} ({icon}, {level}): {filled} of 328 px are filled"
    session.log_report().assert_clean()


def test_reduced_motion_shows_the_card_whole_at_once(start):
    session = start(env={"BINGUX_REDUCED_MOTION": "1"})
    blank = session.settled().pixels.copy()
    show(session, "audio-volume-high-symbolic", "Speakers", 0.8, 1.0)
    # Two frames 60 ms apart once the card is up: the second is the same picture as the first, with no fade or scale in progress.

    def up():
        shot = session.capture().pixels.copy()
        return [shot] if changed_box(blank, shot) is not None else None

    first = session.wait_until(up, 10, "the card to appear", interval=0.05)[0]
    time.sleep(0.06)
    second = session.capture().pixels.copy()
    assert changed_box(first, second) is None, "no fade or scale in progress"


def test_a_reload_of_the_plugin_leaves_one_working_osd_with_the_new_setting(start):
    """A native plugin has no process to kill: its restart is a reload. Changing its block in `config.kdl` and reloading the
    configuration starts a new generation; the old one retires and takes its nodes, so exactly one card shows, and where the new
    setting puts it."""
    session = start()
    blank = session.settled().pixels.copy()
    _, before = card_box(session, blank, "audio-volume-high-symbolic", "Speakers", 0.8, 1.0)
    assert before is not None
    config = session.root / "home" / ".config" / "gnoblin" / "config.kdl"
    config.write_text(config.read_text().replace("osd {", "osd {\n    dock-clearance 304", 1))
    session.gnoblinctl("config", "reload")
    # The new generation exports `osd::show` again once its `main` has run.
    session.wait_until(
        lambda: (
            plugin_state(session) == "running"
            and session.run(
                ["gnoblinctl", "plugin", "call", "osd::show", "dialog-information-symbolic", ""], check=False
            ).returncode
            == 0
        ),
        60,
        "the osd plugin to run again",
        interval=0.5,
    )
    time.sleep(2.5)
    blank = session.settled().pixels.copy()
    _, after = card_box(session, blank, "audio-volume-high-symbolic", "Speakers", 0.8, 1.0)
    assert after is not None
    assert before[3] - after[3] in range(190, 210), (
        before,
        after,
        "the card sits 200 px higher with the new clearance",
    )
    assert after[3] - after[1] == before[3] - before[1], (
        before,
        after,
        "the same card, not two stacked by two generations",
    )
