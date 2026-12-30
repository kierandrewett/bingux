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
* With no dock in the session the card sits at the default 120 px from the bottom edge; `test_dock_edge.py` runs it over a dock
  whose edge moves.
* The outlines are node effects drawn by the compositor, so their anti-aliasing differs from Qt's by a few levels at the corners.
* The card has no backdrop blur, as in the QML.
* The card's chrome (the fill, the outlines) is the shell's one palette in every colour scheme, as the QML's is, and the accent
  follows GNOME's `accent-color` and `color-scheme` live as the QML's does (`test_an_unpinned_card_follows_the_desktops_accent_and_scheme`).
  A `BINGUX_COLOR_SCHEME` or `BINGUX_ACCENT` pin in the plugin's environment wins over the settings.
* Text is drawn in greyscale by Skia where Qt used LCD sub-pixel anti-aliasing, so a pair of shots differs in the colour fringes of
  every glyph and the strokes read a little lighter.
"""

from __future__ import annotations

import shutil
import time
from typing import NamedTuple

import numpy as np
import pytest
from bxdesktop import Session, backdrop
from bxdesktop.kdl import SessionConfig, native_plugin
from bxdesktop.load import ColdBusyMachine, fontconfig_files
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

    def start(env: dict[str, str] | None = None, name: str = "", wallpaper: bool = False, **settings) -> Session:
        """With `wallpaper`, the desktop behind the card is a bright solid picture, so a card that draws black around itself
        shows (the compositor's own background is black)."""
        config = SessionConfig(
            renderer=request.config.getoption("--renderer"),
            plugins=(
                *((backdrop.plugin(plugin_stack),) if wallpaper else ()),
                native_plugin("osd", osd_binary, **settings),
            ),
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
            home_files=backdrop.HOME_FILES if wallpaper else {},
        )
        sessions.append(session)
        session.start()
        session.wait_until(lambda: plugin_state(session) == "running", 30, "the osd plugin to run")
        if wallpaper:
            backdrop.show(session)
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


class Frame(NamedTuple):
    """One capture of a [`Watch`]: when it started and ended (seconds since the epoch) and what it has."""

    started: float
    ended: float
    pixels: np.ndarray


class Watch:
    """A grim loop inside the session that captures one region of the output again and again, back to back, and stamps each
    capture with the time it started and the time it ended. A capture is written raw (PPM) and is of a region the size of the card,
    so it is the wait for the compositor's frame and little else; what it has was in the compositor's frame at some moment between
    the two stamps."""

    def __init__(self, session: Session, region: tuple[int, int, int, int]) -> None:
        x, y, width, height = region
        self.directory = session.root / "tmp" / "watch"
        shutil.rmtree(self.directory, ignore_errors=True)
        self.directory.mkdir(parents=True)
        script = (
            "i=0; while [ ! -e /tmp/watch/stop ]; do i=$((i+1)); s=$(date +%s%N); "
            f"grim -t ppm -g '{x},{y} {width}x{height}' /tmp/watch/$i.ppm; "
            "e=$(date +%s%N); echo $i $s $e >> /tmp/watch/times; done"
        )
        self.loop = session.spawn(["sh", "-c", script], name="watch")
        self.frames: list[Frame] = []
        self._lines = 0

    def read(self) -> list[Frame]:
        """The captures made so far."""
        try:
            lines = (self.directory / "times").read_text().splitlines()
        except FileNotFoundError:
            return self.frames
        for line in lines[self._lines :]:
            fields = line.split()
            if len(fields) != 3:
                break  # a line still being written
            self._lines += 1
            index, started, ended = fields
            picture = self.directory / f"{index}.ppm"
            if not picture.exists():
                continue  # a capture grim did not make
            with Image.open(picture) as image:
                pixels = np.asarray(image.convert("RGB")).copy()
            picture.unlink()
            self.frames.append(Frame(int(started) / 1e9, int(ended) / 1e9, pixels))
        return self.frames

    def stop(self) -> list[Frame]:
        """Ends the loop after its capture in progress and returns every capture."""
        (self.directory / "stop").touch()
        self.loop.process.wait(timeout=60)
        return self.read()


def card_region(session: Session) -> tuple[int, int, int, int]:
    """The card's place on the output with a margin of 10 px, as grim's `-g` takes it: x, y, width, height."""
    _, _, width, height = session.size
    return (width - CARD[0]) // 2 - 10, height - BOTTOM_GAP - CARD[1] - 10, CARD[0] + 20, CARD[1] + 20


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


def test_the_first_card_does_not_wait_for_the_second_stage_of_the_font_warm_up(start):
    """What a card needs is made first, and the rest of the warm-up (the system fonts, the fonts of other scripts: a large file read
    cold) is held here for 8 s, as it is for as long as the disk takes on a busy machine."""
    session = start(env={"BINGUX_WARM_UP_LATE_DELAY_MS": "8000"})
    blank = session.settled().pixels.copy()
    first = seconds_to_the_card(session, blank, "audio-volume-medium-symbolic", "Speakers", 0.63, 1.0)
    session.wait_until(
        lambda: changed_box(blank, session.capture().pixels) is None, 8, "the first card to go", interval=0.3
    )
    time.sleep(9.0)  # the second stage ends
    second = seconds_to_the_card(session, blank, "audio-volume-medium-symbolic", "Speakers", 0.4, 1.0)
    print(
        f"first card {first:.2f} s while the warm-up's second stage was held, second card {second:.2f} s after it ended"
    )
    assert first <= second + 0.75, f"the first card took {first:.2f} s, the second {second:.2f} s"
    log = session.tail("gnoblin.log", 1_000_000)
    assert "ran past its" not in log, "a callback of the plugin thread ran past its budget"


def test_the_first_card_on_a_cold_and_busy_machine_comes_up_and_stays_its_time(
    start, osd_binary, plugin_stack, artifact_root
):
    """The plugin's library, the compositor's, the fonts and fontconfig are out of the page cache and the disk and CPUs are busy
    (every read of the interface font, which the card needs, waits in the disk's queue). The card is asked for as soon as the
    session is up. It comes up when its fonts are made, whole, and it is on show for its 1.5 s from then: a record that aged
    while its card waited would have gone before it was ever drawn.

    How long the card is on show is read from a `Watch`, not from screenshots taken from outside. On a busy machine a screenshot
    from outside takes 0.1 to 0.5 s, and the first one that has the card in it takes longest, so the time between the return of
    that screenshot and the return of the first one without the card was up to 0.4 s less than the time the card was on screen
    (it read 1.07 s for a card that the compositor presented for 1.49 to 1.53 s: Gnoblin's frame hook, in 10 runs on each renderer,
    put the frame with the card 1 to 46 ms after the plugin's clock started and the frame without it 1 to 32 ms after the clock
    ran out). The watch stamps each capture with the time it started and the time it ended, so what it knows is a pair of bounds:
    the card was on show for at least the time from the end of the first capture that has it to the start of the last, and at
    most the time from the start of the capture before the first to the end of the first without it. A stall of the loop on a busy
    machine (up to 0.5 s) widens the pair, so the lower bound alone would fail a card that was shown for its whole time. The test
    fails when the upper bound is under 1.2 s: the card was certainly on show for less. It prints both."""
    cold = [osd_binary, plugin_stack.gnoblin_prefix, *fontconfig_files()]
    with ColdBusyMachine(artifact_root / "load", cold=cold):
        session = start(env={"BINGUX_REDUCED_MOTION": "1"})
        session.settled()
        watch = Watch(session, card_region(session))
        session.wait_until(watch.read, 10, "the first capture of the watch", interval=0.05)
        time.sleep(0.5)  # a few captures of the desktop with no card, to compare the rest with
        asked = time.time()
        show(session, "audio-volume-high-symbolic", "Speakers", 0.8, 1.0)

        def card_came_and_went():
            frames = watch.read()
            card = [changed_box(frames[0].pixels, frame.pixels) is not None for frame in frames]
            return frames if any(card) and not card[-1] else None

        session.wait_until(card_came_and_went, 16, "the card to come and go", interval=0.1)
        frames = watch.stop()
    blank = frames[0]
    assert blank.ended < asked, "the first capture of the watch was taken before the card was asked for"
    card = [changed_box(blank.pixels, frame.pixels) is not None for frame in frames]
    first = card.index(True)
    last = len(card) - 1 - card[::-1].index(True)
    assert all(card[first : last + 1]), "the card goes on showing from its first capture to its last"
    first_picture = frames[first].pixels
    assert all(changed_box(first_picture, frame.pixels) is None for frame in frames[first : last + 1]), (
        "the card is whole when it first shows"
    )
    # The card was up from the end of the first capture that has it to the start of the last, and was not up before the start of the
    # capture before the first nor after the end of the first one without it.
    at_least = frames[last].started - frames[first].ended
    at_most = frames[last + 1].ended - frames[first - 1].started
    print(
        f"card up {frames[first].started - asked:.2f} s after the call, on show for between {at_least:.2f} and {at_most:.2f} s "
        f"({len(frames)} captures)"
    )
    assert at_most >= 1.2, f"the card was on show for at most {at_most:.2f} s (at least {at_least:.2f} s)"
    log = session.tail("gnoblin.log", 1_000_000)
    assert "ran past its" not in log, "a callback of the plugin thread ran past its budget"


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


def test_a_card_leaves_the_desktop_showing_outside_its_rounded_corners(start):
    """The card is a buffer of its own size over the desktop: the pixels outside its rounded corners are clear, so the picture
    behind it shows there and nowhere in or around the card is black."""
    session = start(wallpaper=True)
    blank = session.settled().pixels.copy()
    shot, box = card_box(session, blank, "audio-volume-medium-symbolic", "Speakers", 0.63, 1.0)
    session.screenshot("volume-over-wallpaper")
    assert box is not None, "a card was drawn"
    x0, y0, x1, y1 = box
    black = backdrop.black_pixels(shot, (x0 - 8, y0 - 8, x1 + 8, y1 + 8))
    assert not black, f"{len(black)} black pixels in and around the card: {black[:6]}"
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


INTERFACE = "org.gnome.desktop.interface"


def gsettings(session: Session, key: str, value: str) -> None:
    session.run(["gsettings", "set", INTERFACE, key, value])


def card_colours(session: Session, blank: np.ndarray):
    """The bar's fill and the two outline pixels (the black stroke outside the card and the line inside it), middle of the left edge.

    A card is asked for each time: it leaves after 1.5 s. None until a card is drawn."""
    shot, box = card_box(session, blank, "audio-volume-medium-symbolic", "Speakers", 0.5, 1.0)
    if box is None:
        return None
    x0, y0, _, y1 = box
    middle = (y0 + y1) // 2
    pixel = lambda x, y: tuple(int(channel) for channel in shot.pixels[y, x, :3])  # noqa: E731
    return pixel(x0 + 1 + 100, y0 + 1 + 80), (pixel(x0, middle), pixel(x0 + 1, middle))


def near(colour, expected, tolerance=3):
    return all(abs(a - b) <= tolerance for a, b in zip(colour, expected, strict=True))


def test_an_unpinned_card_follows_the_desktops_accent_and_scheme_with_no_restart(start):
    """`Theme.qml` follows `accent-color` and `color-scheme` live. The software renderer's card follows too: it used to be given the
    start-up appearance again when the renderer turned out to be flat, which dropped what the host had followed.

    The chrome is the shell's one palette in every scheme (`Theme.qml` has one set of surfaces), so the outlines stay as they are."""
    session = start()
    blank = session.settled().pixels.copy()
    gsettings(session, "color-scheme", "'default'")
    gsettings(session, "accent-color", "'blue'")
    session.wait_until(
        lambda: (got := card_colours(session, blank)) and near(got[0], (53, 132, 228)),
        30,
        "the card to be the default scheme's blue",
        interval=0.2,
    )
    default_blue = card_colours(session, blank)
    session.screenshot("default-blue")
    gsettings(session, "color-scheme", "'prefer-dark'")
    session.wait_until(
        lambda: (got := card_colours(session, blank)) and near(got[0], (97, 159, 234)),
        30,
        "the card to turn the dark scheme's blue",
        interval=0.2,
    )
    session.screenshot("dark-blue")
    gsettings(session, "accent-color", "'red'")
    session.wait_until(
        lambda: (got := card_colours(session, blank)) and got[0][0] > got[0][2] + 60,
        30,
        "the card to turn red",
        interval=0.2,
    )
    red = card_colours(session, blank)
    session.screenshot("dark-red")
    assert all(near(a, b, 2) for a, b in zip(default_blue[1], red[1], strict=True)), (
        f"the outlines are the same palette in every scheme and accent: {default_blue[1]} then {red[1]}"
    )
    session.log_report().assert_clean()


def test_a_pin_in_the_environment_wins_over_the_desktops_settings(start):
    session = start(env={"BINGUX_COLOR_SCHEME": "prefer-dark", "BINGUX_ACCENT": "blue"})
    blank = session.settled().pixels.copy()
    gsettings(session, "accent-color", "'red'")
    gsettings(session, "color-scheme", "'default'")
    time.sleep(3)
    colours = card_colours(session, blank)
    assert colours is not None and near(colours[0], (97, 159, 234)), f"the pinned accent holds: {colours}"


def test_a_status_card_has_no_bar_and_a_muted_card_has_a_dim_icon(start):
    session = start()
    session.settled()
    show(session, "display-brightness-symbolic", "")
    time.sleep(0.5)
    shot = session.capture()
    session.screenshot("status")
    # The cards share one bottom edge, BOTTOM_GAP above the output's: a card with a bar is 100 tall and a status card 80. The
    # geometry is read from that, not from a search of the screen, whose box depends on how far the card's fade-in has got.
    _, _, width, height = session.size
    bottom, left = height - BOTTOM_GAP, (width - CARD[0]) // 2
    # A bar's track is 8 px tall and sits 16 px (the card's padding) above the bottom edge, so it covers the rows `bottom - 24` to
    # `bottom - 16`: this row is its middle. It runs from 16 px inside the card's left edge to 16 px inside its right edge, so a
    # row from 4 px in crosses the padding, the track and the padding again: on a card with a bar it is not one colour. A status card
    # is 80 tall, so this row also crosses its icon tile (16 to 64 px in, drawn in the tile colour, which differs from the card's by
    # a few levels): the probe starts past the tile, 72 px in, and still crosses the track of a card with a bar.
    probe = (bottom - 20, slice(left + 72, left + 356), slice(0, 3))
    track = shot.pixels[probe].astype(int)
    assert np.abs(track - track[0]).max() <= 4, "no track on a status card"
    time.sleep(2.0)
    show(session, "audio-volume-muted-symbolic", "Speakers", 0.0, 1.0)
    time.sleep(0.5)
    muted = session.capture()
    with_bar = muted.pixels[probe].astype(int)
    assert np.abs(with_bar - with_bar[0]).max() > 8, (
        "the same row crosses a track on a card with a bar: the probe can see one"
    )
    top = bottom - CARD[1]
    tile = muted.pixels[top + 28 : top + 52, left + 28 : left + 52, :3].astype(int)
    assert tile.max() > 140 and not (tile[..., 2] - tile[..., 0] > 60).any(), "the muted icon is grey, not the accent"
    session.screenshot("muted")


def test_the_card_on_an_output_narrower_than_392_is_as_wide_as_the_output_less_32(start):
    """`OsdCard.qml:66-67`: the free width is the output's less a padding unit of 16 at each side.

    A virtual output takes any mode with pixels (`Backend::test_output` of the headless backend refuses only a zero edge or a
    virtual surface over 8192 px), so 360x300 needs no listed mode. It is 32 px narrower than the card's 392 with its margins, so the
    card has to narrow."""
    session = start()
    output = session._objects("output")[0]["id"]
    session.gnoblinctl("output", "call", str(output), "apply", "mode=360x300@60.000", "scale=1")
    session.relayout()
    time.sleep(1.0)
    blank = session.settled().pixels.copy()
    _, _, width, height = session.size
    assert width == 360, session.size
    _, box = card_box(session, blank, "audio-volume-high-symbolic", "Speakers", 0.8, 1.0)
    session.screenshot("narrow-output")
    assert box is not None
    x0, _, x1, _ = box
    assert abs((x1 - x0) - (360 - 32 + 2)) <= 3, box
    assert abs((x0 + x1) / 2 - width / 2) <= 2, "centred"
    session.log_report().assert_clean()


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


def test_a_reload_of_the_plugin_leaves_one_working_osd_in_the_same_place(start):
    """A native plugin has no process to kill: its restart is a reload. Changing its block in `config.kdl` (a key the plugin does not
    read) and reloading the configuration starts a new generation; the old one retires and takes its nodes, so exactly one card
    shows, where the first one was."""
    session = start()
    blank = session.settled().pixels.copy()
    _, before = card_box(session, blank, "audio-volume-high-symbolic", "Speakers", 0.8, 1.0)
    assert before is not None
    config = session.root / "home" / ".config" / "gnoblin" / "config.kdl"
    config.write_text(config.read_text().replace("osd {", "osd {\n    generation 2", 1))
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
    assert after[1] == before[1] and after[3] == before[3], (
        before,
        after,
        "the card is where the first generation put it",
    )
    assert after[3] - after[1] == before[3] - before[1], (
        before,
        after,
        "the same card, not two stacked by two generations",
    )
