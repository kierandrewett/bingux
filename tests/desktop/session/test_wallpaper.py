"""The wallpaper plugin in a real Gnoblin session (design/surfaces/wallpaper.md).

Each test starts its own headless Gnoblin with only the `wallpaper` plugin, a private home that holds `bingux.toml` and the pictures,
and the virtual keyboard and pointer. What it checks is read from screenshots: the picture covers the output at its own pixels, a
change shows the new one, no picture shows the compositor's own background, a right click opens the menu where it landed, a row of
it starts its program or says that it is missing, and a second output gets the picture too.

Motion is the compositor's, so it is only seen with a renderer that draws it: the motion tests need `--renderer gles`. The software
renderer has no program effects, which the plugin takes (as the QML does of software rendering) for reduced motion, so a picture
appears at once there, and the tests that follow say so.

Differences from the QML shell that remain (parity shots: `~/.cache/bingux-shell-port/parity/wallpaper/INDEX.md`), each with its reason:

* The card fades in over 160 ms and out over 120 ms and opens from 0.9 about its top middle, as the QML's does; the compositor
  plays both (`test_the_card_grows_from_0_9_about_its_top_middle`). Only `--renderer gles` shows them.
* The labels of the reference harness are about 8 % narrower than the shell's: its session has no Adwaita Sans, the shell's face,
  and falls back to Noto Sans. The card is as wide as its widest label wants and at least 220 px (`TrayMenu.qml:24-35`), so it
  is 222 px wide with Adwaita Sans (the widest label, "Change Background…", is 158 px wide) and 220 px in the reference.
* The unset desktop shows Gnoblin's own background colour; the reference harness's compositor had its own. Nothing is drawn by
  the plugin in either.
* The picture is resampled with Catmull-Rom at the output's pixels; Qt's smooth scaler differs by a few levels at edges. A picture
  of the output's own size is copied exactly.
* The Settings page is started by Gnoblin directly; the QML went through `application_spawn.py`, which only resets an inherited
  negative nice.
* A first show and a cross-fade are seen only with `--renderer gles`; the software renderer has no program effects, which the
  plugin takes (as the QML takes software rendering) for reduced motion.
"""

from __future__ import annotations

import shutil
import stat
import tempfile
import time
from pathlib import Path

import numpy as np
import pytest
from bxdesktop import Session
from bxdesktop.kdl import SessionConfig, native_plugin
from PIL import Image

pytestmark = pytest.mark.needs_gnoblin

BACKGROUND = (0x3A, 0x3D, 0x46)  # not Gnoblin's: only used to tell "a picture" from "no picture" by what is not this


def make_picture(path: Path, width: int, height: int, seed: int) -> Path:
    """A picture whose colour changes with both axes, so a crop or a shift shows, with a marker in each corner."""
    x = np.linspace(0, 255, width, dtype=np.float32)[None, :].repeat(height, 0)
    y = np.linspace(0, 255, height, dtype=np.float32)[:, None].repeat(width, 1)
    pixels = np.stack([x, y, np.full_like(x, (seed * 85) % 256)], axis=-1).astype(np.uint8)
    pixels[:12, :12] = (255, 0, 0)
    pixels[:12, -12:] = (0, 255, 0)
    pixels[-12:, :12] = (0, 0, 255)
    pixels[-12:, -12:] = (255, 255, 0)
    path.parent.mkdir(parents=True, exist_ok=True)
    Image.fromarray(pixels).save(path)
    return path


def covered(picture: Path, width: int, height: int) -> np.ndarray:
    """What the picture looks like covering a `width` by `height` output: scaled to reach every edge, cropped at the middle."""
    image = Image.open(picture).convert("RGB")
    ratio = max(width / image.width, height / image.height)
    scaled = image.resize(
        (max(width, round(image.width * ratio)), max(height, round(image.height * ratio))), Image.LANCZOS
    )
    left, top = (scaled.width - width) // 2, (scaled.height - height) // 2
    return np.asarray(scaled.crop((left, top, left + width, top + height)))


def difference(shot, expected: np.ndarray, at: tuple[int, int] | None = None) -> float:
    """The mean absolute difference per channel, in levels, between what a screenshot shows and what it should show.

    By default `expected` is the whole screenshot, and a screenshot of another size is as far from it as can be. With `at` (x, y)
    it is the part of the screenshot whose top left corner is there: one output of several."""
    pixels = shot.pixels[..., :3]
    if at is not None:
        left, top = at
        height, width = expected.shape[:2]
        pixels = pixels[top : top + height, left : left + width]
    pixels = pixels.astype(np.int16)
    if pixels.shape != expected.shape:
        return 255.0
    return float(np.abs(pixels - expected.astype(np.int16)).mean())


def preferences(path: str) -> str:
    return f'[desktop]\nwallpaper = "{path}"\n'


@pytest.fixture
def wallpaper_binary(plugin_stack):
    binary = plugin_stack.shell_plugin("bingux-shell-wallpaper")
    if binary is None:
        pytest.skip(
            "bingux-shell-wallpaper is not built: `cargo build --manifest-path shell/Cargo.toml` and set BINGUX_SHELL_TARGET"
        )
    return binary


@pytest.fixture
def start(request, plugin_stack, artifact_root, wallpaper_binary):
    """A function that starts a session with the wallpaper plugin; every session it made is stopped afterwards."""
    sessions: list[Session] = []

    def start(
        files: dict[str, bytes | str] | None = None, env: dict[str, str] | None = None, name: str = ""
    ) -> Session:
        config = SessionConfig(
            renderer=request.config.getoption("--renderer"),
            plugins=(native_plugin("wallpaper", wallpaper_binary),),
        )
        label = f"wallpaper-{request.node.name}{name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            # The session points `BINGUX_SETTINGS_BIN` at a built `bingux-settings` when the Cargo target holds one, and the menu
            # starts what that names. The tests that look at what a row starts put a stand-in on the session's PATH, so the menu
            # is told to look the program up there, as it does when nothing names it, whatever the machine has built.
            env={"BINGUX_SETTINGS_BIN": "bingux-settings", **(env or {})},
            home_files=files or {},
        )
        sessions.append(session)
        session.start()
        session.wait_until(lambda: plugin_state(session) == "running", 30, "the wallpaper plugin to run")
        return session

    yield start
    for session in sessions:
        session.stop()
        session.assert_ended()


def plugin_state(session: Session) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == "wallpaper"), {}).get("state")


def physical(session: Session, scale: float = 1.0) -> tuple[int, int]:
    _, _, width, height = session.size
    return round(width * scale), round(height * scale)


def wait_for_picture(
    session: Session,
    expected: np.ndarray,
    tolerance: float = 3.0,
    timeout: float = 30.0,
    what: str = "the picture",
    at: tuple[int, int] | None = None,
):
    """Poll screenshots until one is within `tolerance` levels of `expected` (at `at`, see `difference`); return it."""
    latest = {}

    def close():
        shot = session.capture()
        latest["difference"] = difference(shot, expected, at)
        latest["shot"] = shot
        return shot if latest["difference"] <= tolerance else None

    try:
        return session.wait_until(close, timeout, what, interval=0.4)
    except TimeoutError as error:
        session.screenshot("never-matched")
        raise AssertionError(
            f"{what} was not shown: last difference {latest.get('difference')} levels; {error}"
        ) from error


def set_scale(session: Session, scale: float) -> None:
    output = session._objects("output")[0]["id"]
    session.gnoblinctl("output", "call", str(output), "apply", f"scale={scale}")
    session.relayout()
    time.sleep(1.0)


def fake_program(session: Session, name: str, body: str) -> Path:
    """A program in the session's PATH (`/tmp/bin`)."""
    program = session.root / "tmp" / "bin" / name
    program.write_text(f"#!/bin/sh\n{body}\n")
    program.chmod(program.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    return program


# ---- the picture ------------------------------------------------------------------------------------------------------------


def test_with_no_picture_the_compositors_own_background_shows(start):
    session = start()
    shot = session.settled()
    assert shot.is_blank(), "one flat colour: nothing is drawn over the compositor's background"
    session.log_report().assert_clean()


def start_with_pictures(
    start, pictures: dict[str, tuple[int, int, int]], settings: str | None = "a.png", env=None, name=""
):
    """A session whose home holds `pictures` (name: (width, height, seed)) under Pictures, set to `settings` when given."""
    files: dict[str, bytes | str] = {}
    scratch = Path(tempfile.mkdtemp(prefix="bingux-wallpaper-pictures-"))
    for file, (width, height, seed) in pictures.items():
        made = make_picture(scratch / file, width, height, seed)
        files[f"Pictures/{file}"] = made.read_bytes()
    shutil.rmtree(scratch, ignore_errors=True)
    session = start(files=files, env=env, name=name)
    if settings:
        write_preferences(session, settings)
        width, height = physical(session)
        wait_for_picture(
            session,
            covered(session.root / "home" / "Pictures" / settings, width, height),
            tolerance=4.0,
            what="the picture",
        )
    return session


def write_preferences(session: Session, name: str) -> None:
    """Sets `desktop.wallpaper` to a file of the session's Pictures (a name) or to a path as the session sees it."""
    path = name if name.startswith("/") else f"{session.home}/Pictures/{name}"
    target = session.root / "home" / ".config" / "bingux" / "bingux.toml"
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(preferences(path))


@pytest.mark.parametrize("scale", [1.0, 2.0])
def test_a_picture_covers_every_pixel_of_the_output_at_scale_1_and_2(start, scale):
    session = start_with_pictures(start, {"a.png": (1920, 1080, 1)}, name=f"-{scale}")
    if scale != 1.0:
        set_scale(session, scale)
    width, height = physical(session, scale)
    session.screenshot("covered")
    expected = covered(Path(session.root / "home" / "Pictures" / "a.png"), width, height)
    shot = wait_for_picture(session, expected, tolerance=4.0 if scale != 1.0 else 2.0)
    assert shot.size == (width, height)
    session.screenshot(f"covered-{scale}")


def test_a_picture_with_another_shape_is_cropped_at_the_middle_not_stretched(start):
    session = start_with_pictures(start, {"a.png": (2000, 1000, 2)})
    width, height = physical(session)
    expected = covered(Path(session.root / "home" / "Pictures" / "a.png"), width, height)
    wait_for_picture(session, expected, tolerance=4.0)


def test_changing_the_preference_shows_the_other_picture_and_clearing_it_shows_the_background(start):
    session = start_with_pictures(start, {"a.png": (1920, 1080, 1), "b.png": (1920, 1080, 2)})
    width, height = physical(session)
    pictures = session.root / "home" / "Pictures"
    wait_for_picture(session, covered(pictures / "a.png", width, height), what="the first picture")
    write_preferences(session, "b.png")
    wait_for_picture(session, covered(pictures / "b.png", width, height), what="the second picture")
    # A path that is not a picture, then no path at all: with nothing else to show, the background.
    write_preferences(session, "missing.png")
    time.sleep(2.5)
    still = session.capture()
    assert difference(still, covered(pictures / "b.png", width, height)) <= 3.0, (
        "a path that does not read keeps what was shown"
    )
    (session.root / "home" / ".config" / "bingux" / "bingux.toml").write_text('[desktop]\nwallpaper = ""\n')
    session.wait_until(lambda: session.capture().is_blank(), 20, "the background to show")


def test_a_picture_that_is_not_png_jpeg_or_webp_goes_through_the_resolver_and_a_missing_converter_shows_nothing(start):
    session = start_with_pictures(start, {"a.png": (1920, 1080, 1)}, settings=None)
    path = session.root / "home" / "Pictures" / "a.bmp"
    Image.open(session.root / "home" / "Pictures" / "a.png").save(path)
    write_preferences(session, "a.bmp")
    converter = session.run(["sh", "-c", "command -v magick"], check=False).returncode == 0
    if converter:
        width, height = physical(session)
        wait_for_picture(session, covered(path, width, height), tolerance=4.0, what="the converted picture")
    else:
        time.sleep(3.0)
        assert session.capture().is_blank(), "no magick: the conversion fails and the desktop shows no picture"


# ---- motion -----------------------------------------------------------------------------------------------------------------


def burst(session: Session, count: int, arrived=None, limit: int = 60) -> list[tuple[float, np.ndarray]]:
    """`count` captures in a row, and more (up to `limit`) until `arrived(frame)` holds, so a slow machine's burst still ends on
    the picture however late it began."""
    frames: list[tuple[float, np.ndarray]] = []
    while len(frames) < limit and (len(frames) < count or (arrived is not None and not arrived(frames[-1][1]))):
        frames.append((time.monotonic(), session.capture().pixels[..., :3].copy()))
    return frames


def too_slow_to_sample(frames, fade: float = 0.9) -> bool:
    """Whether the captures were too far apart to be sure of catching a frame of a fade of `fade` seconds."""
    return (frames[-1][0] - frames[0][0]) / max(len(frames) - 1, 1) > fade / 3


def difference_to(frame: np.ndarray, expected: np.ndarray) -> float:
    return float(np.abs(frame.astype(np.int16) - expected.astype(np.int16)).mean())


@pytest.mark.parametrize("renderer", ["gles"])
def test_the_first_show_fades_in_over_900_ms_and_zooms_out(request, start, renderer):
    if request.config.getoption("--renderer") != renderer:
        pytest.skip("motion is drawn by the gles renderer: run with --renderer gles")
    session = start_with_pictures(start, {"a.png": (1920, 1080, 1)}, settings=None, name="-first")
    pictures = session.root / "home" / "Pictures"
    width, height = physical(session)
    write_preferences(session, "a.png")
    final = covered(pictures / "a.png", width, height).astype(np.int16)
    frames = burst(session, 24, arrived=lambda frame: difference_to(frame, final) <= 3.0)
    steps = [difference_to(frame, final) for _, frame in frames]
    assert steps[0] > steps[-1], "the picture arrives"
    assert steps[-1] <= 3.0, f"and it ends as the picture: {steps}"
    session.screenshot("first-show-end")
    if too_slow_to_sample(frames):
        pytest.skip("each capture takes too long on this machine to be sure of a frame of a 900 ms fade")
    assert any(5.0 < step for step in steps[:-1]), f"a frame between nothing and the picture: {steps}"


@pytest.mark.parametrize("renderer", ["gles"])
def test_a_change_crossfades_and_never_shows_the_background(request, start, renderer):
    if request.config.getoption("--renderer") != renderer:
        pytest.skip("motion is drawn by the gles renderer: run with --renderer gles")
    session = start_with_pictures(start, {"a.png": (1920, 1080, 1), "b.png": (1920, 1080, 3)}, name="-change")
    pictures = session.root / "home" / "Pictures"
    width, height = physical(session)
    wait_for_picture(session, covered(pictures / "a.png", width, height), what="the first picture")
    time.sleep(1.5)
    write_preferences(session, "b.png")
    first, second = (
        covered(pictures / "a.png", width, height).astype(np.int16),
        covered(pictures / "b.png", width, height).astype(np.int16),
    )
    frames = burst(session, 30, arrived=lambda frame: difference_to(frame, second) <= 3.0)
    mixes = []
    for _, frame in frames:
        frame = frame.astype(np.int16)
        near_a, near_b = float(np.abs(frame - first).mean()), float(np.abs(frame - second).mean())
        mixes.append((near_a, near_b))
        flat = float(frame.std())
        assert flat > 20.0, "the backdrop never shows through the fade"
    assert mixes[-1][1] <= 3.0, mixes
    if too_slow_to_sample(frames, 0.6):
        pytest.skip("each capture takes too long on this machine to be sure of a frame of a 600 ms fade")
    assert any(a > 3.0 and b > 3.0 for a, b in mixes), f"a frame that is neither: {mixes}"


# ---- the menu ---------------------------------------------------------------------------------------------------------------


def popup_box(session: Session, shot_before, shot_after) -> tuple[int, int, int, int] | None:
    """The bounding box of what changed between two screenshots: the menu card."""
    changed = (
        np.abs(shot_after.pixels[..., :3].astype(np.int16) - shot_before.pixels[..., :3].astype(np.int16)).max(axis=-1)
        > 5
    )
    rows, columns = np.where(changed)
    if rows.size == 0:
        return None
    return int(columns.min()), int(rows.min()), int(columns.max()) + 1, int(rows.max()) + 1


def open_menu(session: Session, before, x: int, y: int):
    """Right-click at (x, y) and wait for the card to be drawn; return its box and the screenshot, both once it has settled.

    The first menu of a session makes its popup in the plugin's own thread, which takes as long as the machine is busy, so the
    card is waited for and not assumed after a fixed pause."""
    session.click(x, y, button="right")
    session.wait_until(lambda: popup_box(session, before, session.capture()), 30, "the menu to be drawn", interval=0.3)
    opened = session.settled()
    return popup_box(session, before, opened), opened


# What the card is made of (`TrayMenu.qml:24-35,221,292`, `ShellPopup.qml`): rows 38 px high and 2 px apart, inside 8 px of card, at
# least 220 px wide (wider when a label wants it), and the 1 px stroke `PanelOutline.qml` draws outside the card, which a screenshot
# shows as part of it.
ROW, ROW_GAP, CARD_INSET, STROKE = 38, 2, 8, 1
CARD_MIN_WIDTH = 220
CARD_HEIGHT = 4 * ROW + 3 * ROW_GAP + 2 * CARD_INSET


def row_centre(box: tuple[int, int, int, int], index: int) -> int:
    """The y of the middle of row `index` of the card whose box, outer stroke included, is `box`."""
    return box[1] + STROKE + CARD_INSET + ROW // 2 + (ROW + ROW_GAP) * index


def row_probe(box: tuple[int, int, int, int]) -> int:
    """An x in every row that is clear of its label (the longest ends 150 px into the card): only the row's fill is there."""
    return box[0] + STROKE + 190


def test_a_right_click_on_the_bare_desktop_opens_the_menu_at_the_pointer_and_escape_closes_it(start):
    session = start_with_pictures(start, {"a.png": (1920, 1080, 1)})
    width, height = physical(session)
    wait_for_picture(session, covered(session.root / "home" / "Pictures" / "a.png", width, height))
    before = session.settled()
    box, opened = open_menu(session, before, 300, 200)
    session.screenshot("menu-open")
    assert box is not None, "the menu is drawn"
    left, top, right, bottom = box
    assert (left, top) == (300, 200) or abs(left - 300) <= 3 and abs(top - 200) <= 3, (
        f"the card's corner is at the pointer: {box}"
    )
    assert bottom - top == CARD_HEIGHT + 2 * STROKE, (
        f"four rows of 38 px, 2 px apart, in 8 px of card and its 1 px stroke: {box}"
    )
    assert CARD_MIN_WIDTH + 2 * STROKE <= right - left <= CARD_MIN_WIDTH + 2 * STROKE + 8, (
        f"no narrower than 220 px: {box}"
    )

    session.key("Escape")
    closed = session.settled()
    assert closed.changed_fraction(before, tolerance=4) < 0.002, "Escape puts the desktop back"

    open_menu(session, before, 300, 200)
    session.click(900, 500)  # an outside click closes it without opening anything else
    assert session.settled().changed_fraction(before, tolerance=4) < 0.002


def card_at(session: Session, before, x: int, y: int) -> bool:
    """Whether one menu card shows, and only it, with its corner at (x, y): a card that still fades out elsewhere widens the box."""
    box = popup_box(session, before, session.capture())
    if box is None:
        return False
    left, top, right, bottom = box
    return (
        abs(left - x) <= 3
        and abs(top - y) <= 3
        and bottom - top == CARD_HEIGHT + 2 * STROKE
        and right - left <= CARD_MIN_WIDTH + 2 * STROKE + 8
    )


def test_right_clicks_straight_after_each_other_close_and_open_the_menu_in_turn(start):
    """A right click while the menu is up closes it, and the next one opens it again where it landed as soon as the first card has
    started to fade out: the plugin lets presses through the catcher from the turn that starts the fade, so a fading card swallows
    no click.

    Each round waits for the fade to show before its second click. A press that comes before the plugin has handled the release
    before it still lands on the catcher (`design/surfaces/wallpaper.md`), and no person clicks that fast."""
    session = start_with_pictures(start, {"a.png": (1920, 1080, 1)})
    width, height = physical(session)
    wait_for_picture(session, covered(session.root / "home" / "Pictures" / "a.png", width, height))
    before = session.settled()
    # Each place is clear of the card the other place opens, so a click there lands on the catcher and not on a row; and both leave
    # room for the whole card right of and below them (the bar's and the dock's room included), so the card's corner lands on the
    # click. Nearer an edge the card slides in from it and its corner is elsewhere.
    left, top, output_width, output_height = session.size
    card_width, card_height = CARD_MIN_WIDTH + 2 * STROKE, CARD_HEIGHT + 2 * STROKE
    first = (left + 120, top + 120)
    second = (first[0] + card_width + 40, first[1] + 40)
    assert (
        second[0] + card_width + 40 <= left + output_width and second[1] + card_height + 120 <= top + output_height
    ), f"both cards fit on the {output_width}x{output_height} output"
    places = [first, second]
    _, opened = open_menu(session, before, *places[0])
    for round_ in range(6):
        x, y = places[(round_ + 1) % 2]
        session.click(x, y, button="right")  # on the open menu's catcher: closes it
        session.wait_until(
            lambda opened=opened: popup_box(session, opened, session.capture()) is not None,
            5,
            f"round {round_}: the open card to start fading out",
            interval=0.02,
        )
        session.click(x, y, button="right")  # on the desktop while that card fades: opens the menu here
        session.wait_until(
            lambda x=x, y=y: card_at(session, before, x, y),
            5,
            f"round {round_}: the menu open at {(x, y)} and the other card gone",
            interval=0.05,
        )
        opened = session.settled()
    # The menu is open at the last round's place: a click at the other place is away from its card, on the catcher.
    away = next(place for place in places if place != (x, y))
    session.click(*away, button="right")
    session.wait_until(
        lambda: popup_box(session, before, session.capture()) is None,
        5,
        "the last click closes the menu",
        interval=0.05,
    )


def test_right_clicks_at_one_place_close_and_open_the_menu_in_turn(start):
    """The card opens with its corner at the pointer, so the next click at the same place lands on the card's own rectangle, at the
    corner its rounding cuts away. It is an outside click like any other: it closes the menu, and the one after it opens it again."""
    session = start_with_pictures(start, {"a.png": (1920, 1080, 1)})
    width, height = physical(session)
    wait_for_picture(session, covered(session.root / "home" / "Pictures" / "a.png", width, height))
    before = session.settled()
    left, top, _, _ = session.size
    x, y = left + 300, top + 200
    for round_ in range(6):
        # A click and the whole fade of the card it closes or opens, so each click meets the state the one before left.
        session.click(x, y, button="right", settle=1.0)
        if round_ % 2 == 0:
            session.wait_until(
                lambda: card_at(session, before, x, y),
                10,
                f"click {round_}: the menu open at the pointer",
                interval=0.1,
            )
        else:
            session.wait_until(
                lambda: popup_box(session, before, session.capture()) is None,
                10,
                f"click {round_}: the menu closed by a click at the place it opened at",
                interval=0.1,
            )


def test_right_clicks_spammed_at_one_place_end_in_a_state_the_next_click_flips(start):
    """A person who right-clicks fast at one place can lose a click to the compositor's turn (docs: `design/surfaces/wallpaper.md`),
    but never leaves the menu in a state that ignores clicks: one click after the spam always turns it round."""
    session = start_with_pictures(start, {"a.png": (1920, 1080, 1)})
    width, height = physical(session)
    wait_for_picture(session, covered(session.root / "home" / "Pictures" / "a.png", width, height))
    before = session.settled()
    left, top, _, _ = session.size
    x, y = left + 300, top + 200
    session.move(x, y)
    for _ in range(14):
        session.click(button="right", settle=0.05)
    time.sleep(1.5)
    was_open = popup_box(session, before, session.settled()) is not None
    session.click(x, y, button="right", settle=1.0)
    if was_open:
        session.wait_until(
            lambda: popup_box(session, before, session.capture()) is None,
            10,
            "one more click to close the open menu",
            interval=0.1,
        )
    else:
        session.wait_until(
            lambda: card_at(session, before, x, y), 10, "one more click to open the closed menu", interval=0.1
        )


def test_a_left_click_on_the_bare_desktop_opens_nothing(start):
    session = start_with_pictures(start, {"a.png": (1920, 1080, 1)})
    before = session.settled()
    session.click(300, 200)
    assert session.settled().changed_fraction(before, tolerance=4) < 0.002


def test_the_menu_works_with_no_picture_set(start):
    session = start()
    before = session.settled()
    _, opened = open_menu(session, before, 300, 200)
    assert opened.changed_fraction(before, tolerance=4) > 0.01


def test_the_menu_keeps_off_the_bottom_and_right_edges(start):
    session = start_with_pictures(start, {"a.png": (1920, 1080, 1)})
    left, top, width, height = session.size
    before = session.settled()
    box, _ = open_menu(session, before, left + width - 2, top + height - 2)
    assert box is not None
    assert box[2] <= left + width - 8 + 2, f"8 px from the right edge: {box}"
    assert box[3] <= top + height - 112 + 2, f"above the dock's room: {box}"


@pytest.mark.parametrize("renderer", ["gles"])
def test_the_card_grows_from_0_9_about_its_top_middle(request, start, renderer):
    """`ShellPopup.qml:97-98,121-129`: a frame of the card while it fades in is smaller than the card at rest, with its top edge and
    its horizontal middle where they are at rest: it grows about the middle of its top edge, not about the middle of the card."""
    if request.config.getoption("--renderer") != renderer:
        pytest.skip("motion is drawn by the gles renderer: run with --renderer gles")
    session = start_with_pictures(start, {"a.png": (1920, 1080, 1)})
    before = session.settled()
    # The first card of a session is made on the plugin's thread and takes as long as the machine is busy: it is opened and
    # closed once so that the second one is quick enough to be seen opening.
    open_menu(session, before, 300, 200)
    session.key("Escape")
    session.settled()
    session.click(300, 200, button="right")
    frames = [(time.monotonic(), session.capture()) for _ in range(12)]
    final = popup_box(session, before, session.settled())
    assert final is not None, "the card ends drawn"
    sampled = [(at, popup_box(session, before, shot)) for at, shot in frames]
    boxes = [box for _, box in sampled if box is not None]
    assert boxes, "a frame shows the card"
    if too_slow_to_sample([(at, None) for at, _ in sampled], fade=0.16):
        pytest.skip("each capture takes too long on this machine to be sure of a frame of a 160 ms fade")
    final_width = final[2] - final[0]
    smaller = [box for box in boxes if box[2] - box[0] < final_width - 6]
    assert smaller, f"a frame has the card smaller than it ends ({final_width} px): {boxes}"
    for left, top, right, bottom in smaller:
        assert abs(top - final[1]) <= 2, (
            f"the top edge stays where it ends: {(left, top, right, bottom)} against {final}"
        )
        assert abs((left + right) / 2 - (final[0] + final[2]) / 2) <= 3, "and so does its middle"


def test_the_card_has_the_qml_s_fill_edges_and_no_shadow(request, start):
    session = start_with_pictures(start, {"a.png": (1920, 1080, 1)})
    before = session.settled()
    box, opened = open_menu(session, before, 300, 200)
    assert box is not None
    left, top, right, bottom = box
    flat = request.config.getoption("--renderer") == "software"
    middle = (top + bottom) // 2
    behind = before.pixels[..., :3].astype(float)
    card = opened.pixels[..., :3].astype(float)

    def near(pixel, expected, tolerance, what):
        assert np.abs(pixel - np.array(expected, dtype=float)).max() <= tolerance, f"{what}: {pixel} is not {expected}"

    # The card's own fill, in the inset between its edge and its rows: `Theme.popupSurface`, rgb 48 at 0.8 over the blurred
    # picture behind it (a picture that varies slowly), or opaque (the flat palette, composed over rgb 27) with no blur.
    inset = (middle, left + STROKE + CARD_INSET // 2)
    if flat:
        near(card[inset], (44, 44, 44), 2, "the fill is opaque in the flat palette")
    else:
        near(card[inset], 0.8 * 48 + 0.2 * behind[inset], 4, "the fill is rgb 48 at 0.8 over the picture")

    # The 1 px stroke outside the card is black at 0.5 (flat: #0b0b0b), and the outline inside the edge is rgb 80 at 0.75 over
    # what is behind it (flat: opaque, composed over the card).
    outside, inside = (middle, left), (middle, left + STROKE)
    if flat:
        near(card[outside], (11, 11, 11), 3, "the outer stroke")
        near(card[inside], (71, 71, 71), 3, "the outline")
    else:
        near(card[outside], 0.5 * behind[outside], 4, "the outer stroke")
        near(card[inside], 0.75 * 80 + 0.25 * behind[inside], 6, "the outline")

    # No shadow: nothing changes beyond the stroke.
    for ring in (3, 6, 12):
        strip = np.abs(card[top:bottom, left - ring] - behind[top:bottom, left - ring]).max()
        assert strip <= 2, f"{ring} px left of the card is untouched: {strip}"
        strip = np.abs(card[bottom + ring - 1, left:right] - behind[bottom + ring - 1, left:right]).max()
        assert strip <= 2, f"{ring} px under the card is untouched: {strip}"


def test_the_arrow_keys_light_the_rows_in_order_and_enter_starts_the_lit_one(start):
    session = start_with_pictures(start, {"a.png": (1920, 1080, 1)})
    fake_program(session, "bingux-settings", 'printf "%s\\n" "$*" >> /tmp/settings-calls')
    fake_program(session, "xdg-terminal-exec", "echo terminal >> /tmp/settings-calls")
    calls = session.root / "tmp" / "settings-calls"
    before = session.settled()
    box, _ = open_menu(session, before, 300, 200)
    assert box is not None
    probe = row_probe(box)

    def lit() -> list[int]:
        """The rows whose probe pixel is lighter than the card's own fill: the rows that have the hover fill."""
        shot = session.settled()
        fill = shot.pixels[row_centre(box, 0) - ROW // 2 - 1, probe, :3].astype(int)  # the gap above the first row
        return [
            index
            for index in range(4)
            if int(shot.pixels[row_centre(box, index), probe, :3].astype(int).sum() - fill.sum()) > 20
        ]

    assert lit() == [], "the menu opens with no row lit"
    session.key("Down")
    assert lit() == [0], "Down lights the first row"
    session.key("Down")
    assert lit() == [1], "and moves to the next"
    session.key("Up")
    assert lit() == [0]
    session.key("Up")
    assert lit() == [3], "Up from the first row wraps to the last"
    session.key("Down")
    assert lit() == [0], "and Down from the last wraps to the first"
    session.key("Down")
    session.key("Return")
    session.wait_until(lambda: calls.exists(), 10, "the lit row to start its program")
    assert calls.read_text().splitlines() == [""], "Enter started Bingux Settings, the second row, with no page"
    assert session.settled().changed_fraction(before, tolerance=4) < 0.002, "and the menu closed"


def test_the_pointer_and_the_keyboard_light_a_row_each(start):
    session = start_with_pictures(start, {"a.png": (1920, 1080, 1)})
    before = session.settled()
    box, _ = open_menu(session, before, 300, 200)
    assert box is not None
    probe = row_probe(box)
    session.key("Down")
    session.key("Down")
    session.move(probe, row_centre(box, 3))
    shot = session.settled()
    fill = shot.pixels[row_centre(box, 0) - ROW // 2 - 1, probe, :3].astype(int).sum()
    lit = [
        index for index in range(4) if int(shot.pixels[row_centre(box, index), probe, :3].astype(int).sum() - fill) > 20
    ]
    assert lit == [1, 3], "the second row from the keyboard and the last from the pointer, at once"


def test_choosing_a_row_starts_its_program_with_the_right_arguments(start):
    session = start_with_pictures(start, {"a.png": (1920, 1080, 1)})
    fake_program(session, "bingux-settings", 'printf "%s\\n" "$*" >> /tmp/settings-calls')
    fake_program(session, "xdg-terminal-exec", "echo terminal >> /tmp/settings-calls")
    before = session.settled()
    calls = session.root / "tmp" / "settings-calls"
    # The rows are 38 px high and 2 px apart, so each is found by where the card is.
    for index, expected in enumerate(["terminal", "", "display", "background"]):
        box, _ = open_menu(session, before, 300, 200)
        assert box is not None
        session.click(box[0] + 40, row_centre(box, index))
        session.wait_until(
            lambda: calls.exists() and len(calls.read_text().splitlines()) == index + 1,
            10,
            f"row {index} to start its program",
        )
        assert calls.read_text().splitlines()[index] == expected, calls.read_text()
        session.settled()


def test_a_missing_program_is_logged_with_the_qml_s_words_and_starts_nothing(start):
    session = start_with_pictures(start, {"a.png": (1920, 1080, 1)})
    before = session.settled()
    box, _ = open_menu(session, before, 300, 200)
    assert box is not None
    session.click(box[0] + 40, row_centre(box, 0))  # Open Terminal: no xdg-terminal-exec in the sandbox
    session.wait_until(
        lambda: (
            "Could not open Terminal: Install a terminal that provides xdg-terminal-exec."
            in session.tail("gnoblin.log", 400)
        ),
        10,
        "the failure to be logged",
    )


# ---- two outputs ------------------------------------------------------------------------------------------------------------


def test_a_second_output_gets_the_picture_and_its_own_menu(start, plugin_stack):
    tool = plugin_stack.shell_binary("bingux-test-output")
    if tool is None:
        pytest.skip("bingux-test-output is not built")
    session = start_with_pictures(start, {"a.png": (1920, 1080, 1)})
    pictures = session.root / "home" / "Pictures"
    first_width, first_height = physical(session)
    wait_for_picture(session, covered(pictures / "a.png", first_width, first_height))
    session.run([str(tool), "add", "800", "600", "100"])
    session.wait_until(lambda: len(session._objects("output")) == 2, 20, "the second output")
    session.relayout()
    shot = wait_for_picture(
        session,
        covered(pictures / "a.png", 800, 600),
        tolerance=4.0,
        timeout=60.0,
        what="the picture on the second output",
        at=(first_width, 0),
    )
    session.screenshot("two-outputs")
    assert shot.size[0] == first_width + 800, "the second output is beside the first"

    before = session.settled()
    box, _ = open_menu(session, before, first_width + 200, 150)
    assert box is not None and box[0] >= first_width, f"the menu opens on the output that was clicked: {box}"


# ---- reload and the pictures of a large output -----------------------------------------------------------------------------


def reload_plugin(session: Session) -> None:
    """Changes the plugin's block in `config.kdl` and reloads the configuration: Gnoblin starts a new generation of the plugin."""
    config = session.root / "home" / ".config" / "gnoblin" / "config.kdl"
    config.write_text(config.read_text().replace("wallpaper {", "wallpaper {\n    generation-marker 2", 1))
    session.gnoblinctl("config", "reload")


def test_a_reload_while_a_picture_is_decoding_and_a_fade_is_running_ends_cleanly_and_shows_the_picture(start):
    """The plugin's threads end with its generation (design/shell.md, "Native plugins"): a reload in the middle of a decode and of a
    reveal leaves one working wallpaper, no panic, and the picture the preferences name."""
    session = start_with_pictures(start, {"a.png": (1920, 1080, 1), "b.png": (3840, 2160, 2)}, settings="a.png")
    write_preferences(session, "b.png")  # a decode of a 4K picture starts
    time.sleep(0.15)
    reload_plugin(session)
    session.wait_until(lambda: plugin_state(session) == "running", 60, "the wallpaper plugin to run again")
    width, height = physical(session)
    wait_for_picture(
        session,
        covered(session.root / "home" / "Pictures" / "b.png", width, height),
        tolerance=4.0,
        timeout=60,
        what="the picture after the reload",
    )
    log = session.tail("gnoblin.log", 100000)
    assert "panicked" not in log, "no thread or callback of either generation panicked"
    assert session.alive


def flat(path: Path, width: int, height: int, rgb: tuple[int, int, int]) -> bytes:
    Image.fromarray(np.full((height, width, 3), rgb, dtype=np.uint8)).save(path)
    return path.read_bytes()


def test_a_change_on_a_4k_output_never_shows_tiles_of_two_pictures_in_one_frame(start):
    """A 4K cover is nine tiles, written over several turns. Both pictures are one flat colour, so a frame with tiles of both shows
    two colours at once: every frame captured while the picture changes must be one colour over the whole output."""
    scratch = Path(tempfile.mkdtemp(prefix="bingux-wallpaper-flat-"))
    red, blue = (200, 40, 40), (40, 40, 200)
    files = {
        "Pictures/red.png": flat(scratch / "red.png", 3840, 2160, red),
        "Pictures/blue.png": flat(scratch / "blue.png", 3840, 2160, blue),
    }
    shutil.rmtree(scratch, ignore_errors=True)
    session = start(files=files)
    output = session._objects("output")[0]["id"]
    session.gnoblinctl("output", "call", str(output), "apply", "mode=3840x2160@60.000", "scale=1")
    session.relayout()
    time.sleep(1.0)
    write_preferences(session, "red.png")
    wait_for_picture(session, np.full((2160, 3840, 3), red, dtype=np.uint8), tolerance=6.0, timeout=60, what="red")
    write_preferences(session, "blue.png")
    grid = [(x, y) for x in (100, 1920, 3740) for y in (100, 1080, 2060)]
    seen = []
    deadline = time.monotonic() + 12.0
    while time.monotonic() < deadline:
        shot = session.capture().pixels
        colours = np.array([shot[y, x, :3] for x, y in grid], dtype=int)
        spread = int((colours.max(axis=0) - colours.min(axis=0)).max())
        seen.append(spread)
        assert spread <= 24, (
            f"a frame shows two pictures: the nine sample points differ by {spread} levels: {colours.tolist()}"
        )
        if abs(int(colours[0][2]) - blue[2]) <= 6 and abs(int(colours[0][0]) - blue[0]) <= 6:
            break
    assert seen, "a frame was captured after the picture was asked to change"
