"""The window switcher in a real Gnoblin session (design/surfaces/switcher.md).

Each test starts its own headless Gnoblin with the switcher plugin (a native plugin: its input filter owns the chords) and
three terminals that fill their windows with one colour each, so a picture of a window in the strip is told from the others by
its colour alone. As in the installed session, Gnoblin's bundled `window-switcher`, `window-menu` and `alerts` are switched off
(`gnoblin/bingux.kdl`, which the harness reads): two of each would answer one chord. Input is real: a virtual keyboard that holds Alt between commands (`tests/lib/virtual-keyboard.c`) and
the virtual pointer.

What is checked is read from screenshots and from the compositor: the strip is drawn centred with one card per window, the
pictures are the windows' own and follow them while the strip is up, the chosen card has a plate behind it, letting go of Alt
focuses the chosen window, Escape and a press outside change nothing, and the strip leaves with a fade under the gles renderer
(the software renderer has no program effects, which the plugin takes for reduced motion, so it leaves at once).

Differences from the QML shell that remain are listed in `design/surfaces/switcher.md`.
"""

from __future__ import annotations

import io
import json
import math
import stat
import time

import numpy as np
import pytest
from bxdesktop import Session
from bxdesktop.kdl import SessionConfig, native_plugin
from PIL import Image

pytestmark = pytest.mark.needs_gnoblin

RED, GREEN, BLUE = (230, 30, 30), (30, 200, 60), (40, 70, 235)
COLOURS = {"red": RED, "green": GREEN, "blue": BLUE}

# The application of each window, for the sessions that ask for them: a desktop entry named as the window's application id, with an
# icon file of one flat colour that no window has, so a card's icon is told by its colour. The window's title is the name the
# terminal is given; the entry's own name differs, so a card that shows the entry's name instead of the title is told too.
APP_ICONS = {"red": (255, 0, 255), "green": (255, 255, 0), "blue": (0, 255, 255)}

# What each window runs: it fills its terminal with the colour in /tmp/colour-NAME, and again whenever that file changes.
COLOUR_LOOP = r"""#!/bin/sh
name=$1
last=
printf '\033[?25l'
while :; do
    c=$(cat "/tmp/colour-$name" 2>/dev/null)
    if [ "$c" != "$last" ]; then
        last=$c
        printf '\033[48;2;%sm\033[2J\033[H' "$c"
    fi
    sleep 0.1
done
"""


@pytest.fixture
def binaries(plugin_stack):
    plugin = plugin_stack.shell_plugin("bingux-shell-switcher")
    if plugin is None:
        pytest.skip(
            "the switcher is not built: `cargo build --manifest-path shell/Cargo.toml -p bingux-shell-switcher` with a"
            " CARGO_TARGET_DIR, then BINGUX_SHELL_TARGET"
        )
    return plugin


@pytest.fixture
def start(request, plugin_stack, artifact_root, binaries):
    """A function that starts a session with the switcher and the given terminals; every session it made is stopped afterwards."""
    sessions: list[Session] = []
    plugin = binaries

    def start(
        windows: tuple[str, ...] = ("red", "green", "blue"),
        files: dict[str, bytes | str] | None = None,
        env: dict[str, str] | None = None,
        name: str = "",
        notifications: bool = False,
        notifications_first: bool = False,
        apps: bool = False,
    ) -> Session:
        plugins = [
            native_plugin("switcher", plugin),
        ]
        if notifications:
            toasts = plugin_stack.shell_plugin("bingux-shell-notifications")
            if toasts is None:
                pytest.skip(
                    "libbingux_shell_notifications.so is not built: `cargo build --manifest-path shell/Cargo.toml`"
                )
            # The order of the config is the order the plugins start in: the switcher asks for the export before it exists, or after.
            plugins.insert(0 if notifications_first else len(plugins), native_plugin("bingux-notifications", toasts))
        config = SessionConfig(renderer=request.config.getoption("--renderer"), plugins=tuple(plugins))
        label = f"switcher-{request.node.name}{name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            env=env or {},
            home_files=files or {},
        )
        if apps:
            session.home_files = {**session.home_files, **app_files(session.home)}
        sessions.append(session)
        session.start()
        session.wait_until(
            lambda: plugin_state(session, "switcher") == "running",
            30,
            "the switcher plugin to run",
        )
        if notifications:
            session.wait_until(lambda: serving_notifications(session), 30, "Gnoblin to serve the notification name")
        loop = session.root / "tmp" / "bin" / "colour-loop"
        loop.write_text(COLOUR_LOOP)
        loop.chmod(loop.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
        for window in windows:
            open_window(session, window)
        return session

    yield start
    for session in sessions:
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


def app_files(home: str) -> dict[str, bytes | str]:
    """The desktop entries and icon files of `APP_ICONS`, as files of the home directory `home`."""
    files: dict[str, bytes | str] = {}
    for name, rgb in APP_ICONS.items():
        icon = io.BytesIO()
        Image.new("RGBA", (64, 64), (*rgb, 255)).save(icon, "PNG")
        files[f".local/share/switcher-icons/{name}.png"] = icon.getvalue()
        files[f".local/share/applications/{name}.desktop"] = (
            f"[Desktop Entry]\nType=Application\nName=Application {name}\nExec=foot\n"
            f"Icon={home}/.local/share/switcher-icons/{name}.png\n"
        )
    return files


def plugin_state(session: Session, name: str) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == name), {}).get("state")


def set_colour(session: Session, name: str, rgb: tuple[int, int, int]) -> None:
    (session.root / "tmp" / f"colour-{name}").write_text("%d;%d;%d" % rgb)


def open_window(session: Session, name: str, rgb: tuple[int, int, int] | None = None, size: str | None = None):
    """A terminal titled `name` that fills itself with one colour; the new window takes focus. `size` is `WIDTHxHEIGHT` in
    pixels; by default the terminal is 50 columns by 14 rows."""
    set_colour(session, name, rgb or COLOURS[name])
    shape = ["-w", size] if size else ["-W", "50x14"]
    client = session.launch(["foot", "-T", name, "-a", name, *shape, "sh", "/tmp/bin/colour-loop", name], title=name)
    session.wait_until(lambda: focused(session) == name, 10, f"{name} to take focus")
    # The terminal's first frame, then a moment for it to be the picture the compositor has.
    session.wait_until(
        lambda: window_box(session.capture(), COLOURS.get(name, rgb)) is not None, 15, f"{name} to be painted"
    )
    time.sleep(0.4)
    return client


def focused(session: Session) -> str | None:
    return next((window["title"] for window in session.windows() if window.get("focused")), None)


def status(session: Session) -> dict:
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


def window_box(shot, rgb, tolerance: int = 6, box=None):
    return shot.find_colour(rgb, tolerance, box)


def key_chord_open(session: Session, backwards: bool = False) -> None:
    """Hold Alt and press Tab (with Shift when `backwards`); Alt stays down."""
    session.key_down("Alt_L")
    if backwards:
        session.key_down("Shift_L", settle=0.05)
    session.key_tap("Tab")
    if backwards:
        session.key_up("Shift_L", settle=0.05)


def step(session: Session, backwards: bool = False) -> None:
    """Another Tab (with Shift when `backwards`) with Alt still down."""
    if backwards:
        session.key_down("Shift_L", settle=0.05)
    session.key_tap("Tab")
    if backwards:
        session.key_up("Shift_L", settle=0.05)


def release_alt(session: Session) -> None:
    session.key_up("Alt_L", settle=0.3)


# How far a window's own colour is above its other channels in a picture: at least 137 on either renderer (the software one draws a
# window gamma 2.2 darker). The translucent strip over a window on a GPU renderer tints it to 91 at most, so a window seen through
# the glass is not taken for a picture.
PURE = 110


def hue_of(rgb) -> str:
    """The family of a colour, from its strongest channel: `red`, `green` or `blue`; `none` for one with no strong channel.

    A picture of a window in the strip is the window's own colour, or the same hue a little darker where the compositor decodes it;
    the hue is what the cards are told apart by."""
    r, g, b = (int(channel) for channel in rgb)
    top = max(r, g, b)
    if top < 90:
        return "none"
    if r == top and r - max(g, b) > PURE:
        return "red"
    if g == top and g - max(r, b) > PURE:
        return "green"
    if b == top and b - max(r, g) > PURE:
        return "blue"
    return "none"


def picture_boxes(shot, box) -> dict[str, tuple[int, int, int, int]]:
    """The picture of each window inside the strip: its box, by the hue of the window it shows.

    A picture is a block of one hue at least 60 pixels across and 60 down; the application icon and the text are smaller. The
    hue is a window's own colour (`PURE`), which the strip's glass over that window on a GPU renderer is not."""
    left, top, right, bottom = box
    region = shot.pixels[top:bottom, left:right, :3].astype(np.int16)
    r, g, b = region[..., 0], region[..., 1], region[..., 2]
    masks = {
        "red": (r > 90) & (r - np.maximum(g, b) > PURE),
        "green": (g > 90) & (g - np.maximum(r, b) > PURE),
        "blue": (b > 90) & (b - np.maximum(r, g) > PURE),
    }
    found = {}
    for name, mask in masks.items():
        rows = np.nonzero(mask.sum(axis=1) >= 60)[0]
        columns = np.nonzero(mask.sum(axis=0) >= 60)[0]
        if len(rows) and len(columns):
            found[name] = (
                left + int(columns.min()),
                top + int(rows.min()),
                left + int(columns.max()) + 1,
                top + int(rows.max()) + 1,
            )
    return found


def strip_box(session: Session, baseline, shot=None):
    """The strip's rectangle: the bounding box of what the strip paints over the screen it came to.

    Where the screen differs from the baseline there is the strip and, on a renderer with shadows, the shadow. The shadow only
    darkens what is round the strip, so a pixel that is the baseline's own colour scaled down is the shadow's; the rest is the
    strip's: its fill (grey over black, and over a window on the software renderer; a tint of what is behind it on a GPU renderer,
    whose glass is translucent), its outline and its pictures. A row or a column counts when 40 of its pixels are the strip's, so a
    text cursor is not taken for it."""
    shot = shot or session.capture()
    pixels = shot.pixels[..., :3].astype(np.int32)
    before = baseline.pixels[..., :3].astype(np.int32)
    changed = np.abs(pixels - before).max(axis=2) > 24
    if int(changed.sum()) < 400:
        return None
    weight = (before * before).sum(axis=2)
    scale = (pixels * before).sum(axis=2) / np.maximum(weight, 1)
    shadow = (weight > 0) & (scale < 1) & (np.abs(pixels - scale[..., None] * before).max(axis=2) <= 6)
    painted = changed & ~shadow
    rows = np.nonzero(painted.sum(axis=1) >= 40)[0]
    columns = np.nonzero(painted.sum(axis=0) >= 40)[0]
    if not len(rows) or not len(columns):
        return None
    return int(columns[0]), int(rows[0]), int(columns[-1]) + 1, int(rows[-1]) + 1


def plate_lit(shot, picture) -> bool:
    """Whether the selection plate is behind the card whose picture is at `picture`.

    The card's padding is 8 px: 4 px left of the picture is on the plate when the card is chosen, and 12 px left of it is the
    strip's own fill between the cards and its edge; the plate is lighter than the fill."""
    y = (picture[1] + picture[3]) // 2
    inside = int(shot.pixels[y, picture[0] - 4, :3].astype(int).mean())
    fill = int(shot.pixels[y, picture[0] - 12, :3].astype(int).mean())
    return inside - fill > 10


def lit_cards(shot, pictures) -> list[str]:
    return [name for name, picture in pictures.items() if plate_lit(shot, picture)]


def in_order(pictures) -> list[str]:
    """The windows by their cards' places in the strip: rows from the top, then left to right."""
    return sorted(pictures, key=lambda name: (pictures[name][1] // 40, pictures[name][0]))


def wait_strip(session: Session, baseline, timeout: float = 15.0):
    return session.wait_until(lambda: strip_box(session, baseline), timeout, "the strip to be drawn")


def strip_gone(session: Session, baseline, box) -> bool:
    """Whether the strip's place looks as it did before the strip came: the windows do not move, so only the strip changes it."""
    return session.capture().changed_fraction(baseline, box, tolerance=24) < 0.002


def wait_gone(session: Session, baseline, box, timeout: float = 10.0):
    session.wait_until(lambda: strip_gone(session, baseline, box), timeout, "the strip to go")


def open_strip(session: Session, name: str, backwards: bool = False, first: list | None = None):
    """Alt+Tab (Alt stays down), wait for the strip to be drawn and still, and look at it: `(baseline, box, shot, pictures)`.

    With a list as `first`, the first picture that has the strip in it is put in the list as well."""
    baseline = session.settled()
    key_chord_open(session, backwards)
    if first is None:
        wait_strip(session, baseline)
    else:
        first.append(wait_strip_shot(session, baseline))
    shot = session.settled()
    box = strip_box(session, baseline, shot)
    assert box is not None
    # A window's picture can arrive a moment after the strip: wait until there is one for each window the session lists.
    wanted = len(status(session)["windows"])
    try:
        session.wait_until(
            lambda: len(picture_boxes(session.capture(), strip_box(session, baseline) or box)) == wanted,
            15,
            "a picture of each window in the strip",
            interval=0.4,
        )
    except TimeoutError:
        # Keep what the strip showed: which pictures were there, and the screen they were read from.
        late = session.screenshot(f"{name}-pictures-missing")
        found = picture_boxes(late, strip_box(session, baseline) or box)
        raise TimeoutError(
            f"{wanted} pictures wanted in the strip, found {sorted(found)} (screenshot {name}-pictures-missing)"
        ) from None
    shot = session.settled()
    box = strip_box(session, baseline, shot) or box
    shot = session.screenshot(name)
    return baseline, box, shot, picture_boxes(shot, box)


# ---- the two risky paths ----------------------------------------------------------------------------------------------------


def test_alt_tab_through_the_input_filter_opens_a_session(start):
    """Alt+Tab, bound by the plugin and followed by its input filter, opens a session."""
    session = start()
    assert focused(session) == "blue"
    assert status(session)["active"] is False
    key_chord_open(session)
    opened = session.wait_until(lambda: status(session) if status(session)["active"] else None, 10, "a session to open")
    assert opened["selected"] == "green", "the first step goes to the second window of the focus history"
    assert opened["windows"] == ["blue", "green", "red"], "the history is the focus history, focused window first"
    session.screenshot("session-open")
    release_alt(session)
    session.wait_until(lambda: status(session)["active"] is False, 10, "the session to end on the release of Alt")


def test_live_pictures_of_the_windows_are_drawn_in_the_strip(start):
    """The strip's pictures are `view` nodes of the real windows: each card shows its window's own colour."""
    session = start()
    _, box, shot, pictures = open_strip(session, "strip")
    assert set(pictures) == {"red", "green", "blue"}, f"a picture of each window in the strip {box}: found {pictures}"
    assert in_order(pictures) == ["blue", "green", "red"], "the cards go in the focus history's order"
    for name, (left, top, right, bottom) in pictures.items():
        assert bottom - top == 120, f"{name}: the picture is 120 px tall"
        assert hue_of(shot.mean_colour((left + 8, top + 8, right - 8, bottom - 8))) == name
    release_alt(session)


def test_a_picture_has_the_frames_5_px_corners(start):
    """A picture is rounded as its frame is (`Theme.barControlRadius`, 5 px): it is not rounded by more, or by none."""
    session = start()
    _, _, shot, pictures = open_strip(session, "corners")
    release_alt(session)

    def inset(name: str, row: int) -> int:
        """How many pixels in from its left edge the picture's hue starts, on `row` rows below its top."""
        left, top, right, _ = pictures[name]
        pixels = shot.pixels[top + row, left:right, :3]
        return next((x for x, pixel in enumerate(pixels) if hue_of(pixel) == name), right - left)

    for name in pictures:
        assert inset(name, 0) >= 2, f"{name}: the top row is rounded off"
        assert inset(name, 6) <= 1, f"{name}: below the 5 px corner the picture is as wide as its frame"


def test_the_pictures_are_the_windows_own_colours(request, start):
    """A picture is the window as the compositor draws it: its mean colour is the window's, within what a scaled copy changes.

    Remaining difference: the software renderer draws a `view` of a window about a gamma 2.2 darker than the window itself
    (a blue window of 38, 69, 235 is 5, 15, 212 in its card), so this fails there; the gles renderer draws it exactly. The
    defect is in the compositor's software path, not in the strip."""
    if request.config.getoption("--renderer") == "software":
        request.applymarker(
            pytest.mark.xfail(
                strict=True,
                reason=(
                    "Gnoblin's software renderer draws a view of a window about gamma 2.2 darker than the window: "
                    "https://github.com/kierandrewett/gnoblin/issues/892"
                ),
            )
        )
    session = start()
    _, _, shot, pictures = open_strip(session, "colours")
    release_alt(session)
    for name, (left, top, right, bottom) in pictures.items():
        picture = shot.mean_colour((left + 8, top + 8, right - 8, bottom - 8))
        assert all(abs(a - b) <= 6 for a, b in zip(picture, COLOURS[name], strict=True)), (
            f"{name}: {picture} against {COLOURS[name]}"
        )


def test_the_pictures_follow_their_windows_while_the_strip_is_up(start):
    """The pictures are live: a window that changes colour changes in its card, with no second Alt+Tab."""
    session = start()
    _, box, _, pictures = open_strip(session, "live-before")
    assert hue_of(session.capture().mean_colour(tuple(pictures["red"]))) == "red"
    set_colour(session, "red", (240, 220, 20))
    session.wait_until(
        lambda: (
            session.capture().mean_colour(
                (pictures["red"][0] + 8, pictures["red"][1] + 8, pictures["red"][2] - 8, pictures["red"][3] - 8)
            )[1]
            > 140
        ),
        15,
        "the red window's card to turn yellow",
    )
    session.screenshot("live-after")
    release_alt(session)


# ---- the session: cycling, choosing, cancelling -------------------------------------------------------------------------------


def test_the_first_step_chooses_the_window_used_before_and_a_plate_is_behind_it(start):
    session = start()
    _, _, shot, pictures = open_strip(session, "first-step")
    assert lit_cards(shot, pictures) == ["green"], (
        f"the plate is behind the second window only: {lit_cards(shot, pictures)}"
    )
    assert status(session)["selected"] == "green"
    release_alt(session)


def test_tab_goes_on_and_shift_tab_goes_back_and_both_wrap(start):
    session = start()
    open_strip(session, "cycle-first")
    chosen = []
    for backwards in (False, True, True, True, False):
        step(session, backwards)
        chosen.append(status(session)["selected"])
    # The history is blue, green, red and the first step chose green: Tab goes to red, Shift+Tab back to green and on to blue,
    # Shift+Tab again wraps to red, and Tab wraps to blue.
    assert chosen == ["red", "green", "blue", "red", "blue"], chosen
    release_alt(session)


def test_the_plate_follows_the_choice(start):
    session = start()
    _, _, _, pictures = open_strip(session, "plate-green")
    step(session)
    shot = session.settled()
    session.screenshot("plate-red")
    assert lit_cards(shot, pictures) == ["red"]
    step(session, backwards=True)
    step(session, backwards=True)
    shot = session.settled()
    session.screenshot("plate-blue")
    assert lit_cards(shot, pictures) == ["blue"]
    release_alt(session)


def test_the_first_step_back_chooses_the_oldest_window(start):
    session = start()
    _, _, shot, pictures = open_strip(session, "backwards", backwards=True)
    assert status(session)["selected"] == "red"
    assert lit_cards(shot, pictures) == ["red"]
    release_alt(session)


def test_letting_go_of_alt_focuses_the_chosen_window_and_the_strip_goes(start):
    session = start()
    baseline, box, _, _ = open_strip(session, "before-release")
    assert focused(session) == "blue"
    release_alt(session)
    session.wait_until(lambda: focused(session) == "green", 10, "the chosen window to take focus")
    wait_gone(session, baseline, box)
    assert status(session)["active"] is False
    session.screenshot("after-release")


def test_return_uses_the_choice_while_alt_is_still_down(start):
    session = start()
    baseline, box, _, _ = open_strip(session, "before-return")
    step(session)
    assert status(session)["selected"] == "red"
    session.key_tap("Return", settle=0.3)
    session.wait_until(lambda: focused(session) == "red", 10, "Return to focus the chosen window")
    wait_gone(session, baseline, box)
    release_alt(session)
    assert focused(session) == "red", "letting go of Alt afterwards changes nothing"
    assert status(session)["active"] is False


def test_escape_changes_nothing_and_the_strip_goes(start):
    session = start()
    baseline, box, _, _ = open_strip(session, "before-escape")
    step(session)
    session.key_tap("Escape", settle=0.3)
    wait_gone(session, baseline, box)
    assert status(session)["active"] is False
    assert focused(session) == "blue"
    release_alt(session)
    time.sleep(0.5)
    assert focused(session) == "blue", "the release of Alt after Escape focuses nothing"
    session.screenshot("after-escape")


def test_a_press_outside_the_strip_changes_nothing_and_closes_it(start):
    session = start()
    baseline, box, _, _ = open_strip(session, "before-outside-click")
    _, _, width, height = session.size
    session.click(60, height - 60, settle=0.5)
    wait_gone(session, baseline, box)
    assert status(session)["active"] is False
    assert focused(session) == "blue"
    release_alt(session)
    time.sleep(0.5)
    assert focused(session) == "blue", "the release of Alt after the click focuses nothing"
    session.screenshot("after-outside-click")


def test_the_strip_closes_on_the_press_outside_not_on_the_release(start):
    """`ShellPopup.qml:177-181`: the catcher's `onPressed` closes it."""
    session = start()
    baseline, box, _, _ = open_strip(session, "before-held-press")
    _, _, width, height = session.size
    session.move(60, height - 60)
    session.press(settle=0.3)
    try:
        assert status(session)["active"] is False, "the strip is gone while the button is still down"
        wait_gone(session, baseline, box)
    finally:
        session.release()
    release_alt(session)


def test_a_press_on_a_card_focuses_its_window(start):
    session = start()
    baseline, box, _, pictures = open_strip(session, "before-card-click")
    left, top, right, bottom = pictures["red"]
    session.click((left + right) // 2, (top + bottom) // 2, settle=0.5)
    session.wait_until(lambda: focused(session) == "red", 10, "the pressed card's window to take focus")
    wait_gone(session, baseline, box)
    release_alt(session)
    assert focused(session) == "red"


def test_the_strip_is_in_the_middle_of_the_output(start):
    session = start()
    _, _, _, pictures = open_strip(session, "centred")
    release_alt(session)
    left, top, width, height = session.size
    # Each picture is 16 px in from the strip's side (8 px of the strip, 8 of its card) and 44 px below its top (8, 8, a 24 px
    # header and 4 px): the shadow and the outline are no part of what is centred.
    first = min(pictures.values(), key=lambda box: box[1])
    last = max(pictures.values(), key=lambda box: box[3])
    across = (min(box[0] for box in pictures.values()) + max(box[2] for box in pictures.values())) / 2
    middle = ((first[1] - 44) + (last[3] + 16)) / 2
    assert abs(across - (left + width / 2)) <= 1.5, across
    assert abs(middle - (top + height / 2)) <= 1.5, middle


def qml_strip(sizes: list[tuple[int, int]], output_width: int) -> tuple[list[tuple[int, int]], int]:
    """The pictures and the strip's width the QML lays out for windows of `sizes`: `WindowSwitcher.qml:45-48` (the wrap
    width), `:245-258` (a picture is 120 px tall at the window's aspect, at most 320 and at most the wrap width less 16 wide;
    a card is 16 px wider, at least 124) and `:259-300,531` (cards wrap into rows 4 px apart, the strip is the widest row and
    8 px each side). A window with no size has the 16:9 frame."""

    def js_round(value: float) -> int:
        return math.floor(value + 0.5)

    wrap = max(240, js_round(output_width * 0.4) - 16)
    pictures = []
    for width, height in sizes:
        aspect = width / height if width > 0 and height > 0 else 16 / 9
        picture_width = max(1, min(wrap - 16, 320, js_round(120 * aspect)))
        pictures.append((picture_width, max(1, js_round(picture_width / aspect))))
    rows: list[int] = []
    row = 0
    for picture_width, _ in pictures:
        card = max(124, picture_width + 16)
        if row and row + 4 + card > wrap:
            rows.append(row)
            row = 0
        row += (4 if row else 0) + card
    rows.append(row)
    return pictures, max(rows) + 16


def check_strip_follows_windows(session: Session) -> None:
    """Open the strip and compare each picture's size and the strip's width with the QML's for the windows' own sizes."""
    windows = {window["title"]: window for window in session.windows()}
    order = ["blue", "green", "red"]
    sizes = [(windows[name]["width"], windows[name]["height"]) for name in order]
    pictures, strip_width = qml_strip(sizes, session.size[2])
    _, box, _, found = open_strip(session, "strip-width")
    release_alt(session)
    for name, (width, height) in zip(order, pictures, strict=True):
        left, top, right, bottom = found[name]
        assert abs((right - left) - width) <= 1 and abs((bottom - top) - height) <= 1, (
            f"{name}: the picture is {right - left}x{bottom - top}, the QML's is {width}x{height}"
            f" for a window of {windows[name]['width']}x{windows[name]['height']}"
        )
    # The box is what the strip paints: its fill, which stops 1 px inside the outline, and each outline ring where it differs enough
    # from what is behind it to count: the strip's width less 3 px up to 2 px more (both rings, on the flat renderer).
    assert -3 <= (box[2] - box[0]) - strip_width <= 2, (
        f"the strip's box is {box[2] - box[0]} px wide, the QML's strip is {strip_width}"
    )


def test_the_pictures_and_the_strip_take_their_size_from_the_windows(start):
    """The strip's width is what the windows' aspects make it, as in the QML: 120 px tall pictures of the window's shape."""
    check_strip_follows_windows(start())


def test_windows_of_the_16_to_9_shape_give_pictures_of_213_by_120(start):
    """16:9 windows (the frame the QML draws for a window that reports no size) give 213 px wide pictures and, in a wide
    enough output, a strip of 711 px; the strip is not narrower for the windows' being a different shape."""
    session = start(windows=())
    for name in ("blue", "green", "red"):
        open_window(session, name, size="640x360")
    windows = {window["title"]: window for window in session.windows()}
    # A terminal snaps to its character cells, so the 640x360 it is asked for comes out a cell or two short; the shape stays 16:9.
    for name in ("blue", "green", "red"):
        width, height = windows[name]["width"], windows[name]["height"]
        assert 620 <= width <= 640 and 340 <= height <= 360 and abs(width / height - 16 / 9) < 0.06, (
            name,
            width,
            height,
        )
    check_strip_follows_windows(session)

    wide, width = qml_strip([(640, 360)] * 3, 1920)
    assert wide == [(213, 120)] * 3
    assert width == 711, "three 16:9 cards of 229 px, 4 px apart, 8 px of padding each side"
    _, narrow = qml_strip([(1000, 640)] * 3, 1920)
    assert narrow == 636, "three 188 px pictures: the same windows 1000 x 640 give the narrower strip"


def test_with_one_window_alt_tab_chooses_it(start):
    session = start(windows=("red",))
    _, _, shot, pictures = open_strip(session, "one-window")
    assert status(session)["windows"] == ["red"]
    assert set(pictures) == {"red"}
    release_alt(session)
    assert focused(session) == "red"


def test_with_no_window_alt_tab_does_nothing(start):
    session = start(windows=())
    baseline = session.settled()
    key_chord_open(session)
    time.sleep(1.0)
    assert status(session)["active"] is False
    assert strip_box(session, baseline) is None
    release_alt(session)


def test_keys_that_are_not_the_switchers_go_nowhere_while_it_is_open(start):
    """A key pressed while the strip is up is taken: the focused terminal hears neither the letter nor the Escape."""
    session = start(windows=())
    typed = session.root / "tmp" / "typed.txt"
    session.launch(["foot", "-T", "typist", "sh", "-c", "cat > /tmp/typed.txt"], title="typist")
    session.wait_until(lambda: focused(session) == "typist", 10, "the terminal to take focus")
    time.sleep(0.6)
    key_chord_open(session)
    session.wait_until(lambda: status(session)["active"], 10, "the switcher to open")
    session.key_tap("a")
    session.key_tap("Escape", settle=0.4)
    release_alt(session)
    session.key_tap("b")
    session.key_tap("Return", settle=0.5)
    session.wait_until(lambda: typed.exists() and typed.read_text(), 10, "the terminal to write what it heard")
    assert typed.read_text() == "b\n", f"the terminal heard {typed.read_text()!r}"


# ---- preferences ----------------------------------------------------------------------------------------------------------------


def test_a_tap_shorter_than_the_show_delay_switches_with_no_strip(start):
    session = start(files={".config/bingux/switcher.json": '{"showDelay": 500}'})
    time.sleep(1.5)  # the plugin reads its preferences when it starts and again each second
    baseline = session.settled()
    session.key_down("Alt_L", settle=0.02)
    session.key_tap("Tab", settle=0.02)
    release_alt(session)
    session.wait_until(lambda: focused(session) == "green", 10, "the tap to switch windows")
    time.sleep(1.0)
    assert status(session)["active"] is False
    assert session.capture().changed_fraction(baseline, (0, 100, 1024, 700), tolerance=24) < 0.002, "no strip was drawn"


def test_held_longer_than_the_show_delay_the_strip_comes(start):
    session = start(files={".config/bingux/switcher.json": '{"showDelay": 500}'})
    time.sleep(1.5)
    baseline = session.settled()
    key_chord_open(session)
    assert status(session)["shown"] is False, "not before the delay"
    wait_strip(session, baseline)
    assert status(session)["shown"] is True
    release_alt(session)


def test_a_disabled_switcher_leaves_alt_tab_alone(start):
    session = start(files={".config/bingux/switcher.json": '{"enabled": false}'})
    time.sleep(1.5)
    baseline = session.settled()
    key_chord_open(session)
    time.sleep(1.0)
    assert status(session)["active"] is False
    assert strip_box(session, baseline) is None
    release_alt(session)
    assert focused(session) == "blue"


def test_the_strip_comes_whole_at_once(start):
    """It has no fade in: the first picture that shows it shows its fill and its pictures as they are when it settles. (The plate
    under the chosen card fades in over 80 ms, as the QML's does, so it is not compared.)"""
    session = start()
    baseline = session.settled()
    key_chord_open(session)
    first = wait_strip_shot(session, baseline)
    settled = session.settled()
    box = strip_box(session, baseline, settled)
    pictures = picture_boxes(settled, box)
    for name, (left, top, right, bottom) in pictures.items():
        region = (left + 8, top + 8, right - 8, bottom - 8)
        a, b = first.mean_colour(region), settled.mean_colour(region)
        assert all(abs(x - y) <= 6 for x, y in zip(a, b, strict=True)), f"{name}: {a} then {b}"
    corner = (box[0] + 10, box[1] + 30)
    assert abs(int(first.pixels[corner[1], corner[0], 0]) - int(settled.pixels[corner[1], corner[0], 0])) <= 3, (
        "the fill is whole"
    )
    release_alt(session)


def wait_strip_shot(session: Session, baseline, timeout: float = 15.0):
    def shot():
        taken = session.capture()
        return taken if strip_box(session, baseline, taken) is not None else None

    return session.wait_until(shot, timeout, "the strip to be drawn", interval=0.02)


def test_the_strip_fades_out_and_is_gone_after_the_fade(request, start):
    """A capture takes longer than the 100 ms fade, so what can be read is that it ends in nothing and never comes back lighter."""
    session = start()
    baseline, box, _, _ = open_strip(session, "fade-before")
    release_alt(session)
    frames = []
    deadline = time.monotonic() + 3.0
    while time.monotonic() < deadline:
        frames.append(session.capture().changed_fraction(baseline, box, tolerance=24))
    assert frames[-1] < 0.002, f"the strip is gone: {frames}"
    assert all(later <= earlier + 0.02 for earlier, later in zip(frames, frames[1:], strict=False)), frames
    session.screenshot("fade-after")


# ---- the notification count on a card -------------------------------------------------------------------------------------

NOTIFICATIONS = "org.freedesktop.Notifications"
NOTIFICATIONS_OBJECT = "/org/freedesktop/Notifications"
BADGE_RED = (229, 47, 60)  # `ThemeQml.notificationBadge` (#e52f3c)


def serving_notifications(session: Session) -> bool:
    done = session.run(
        ["gdbus", "call", "--session", "--dest", NOTIFICATIONS, "--object-path", NOTIFICATIONS_OBJECT,
         "--method", f"{NOTIFICATIONS}.GetServerInformation"],
        check=False,
    )  # fmt: skip
    return done.returncode == 0 and "gnoblin" in done.stdout.lower()


def notify(session: Session, summary: str, app: str, entry: str) -> None:
    """One notification over the session bus, as the application `app` of desktop entry `entry` sends it."""
    hints = f"'urgency': <byte 1>, 'desktop-entry': <'{entry}'>"
    session.run(
        ["gdbus", "call", "--session", "--dest", NOTIFICATIONS, "--object-path", NOTIFICATIONS_OBJECT,
         "--method", f"{NOTIFICATIONS}.Notify", "--", app, "0", "", summary, "", "@as []", f"{{{hints}}}", "0"]
    )  # fmt: skip


def badge_pixels(shot, box) -> int:
    """How many pixels of the strip are the notification badge's red, which no window's colour here is within 10 of."""
    left, top, right, bottom = box
    region = shot.pixels[top:bottom, left:right, :3].astype(np.int16)
    return int((np.abs(region - np.array(BADGE_RED)).max(axis=2) <= 10).sum())


@pytest.mark.parametrize("notifications_first", [False, True], ids=["switcher-first", "notifications-first"])
def test_a_cards_notification_count_comes_from_the_notifications_plugin_and_follows_it(start, notifications_first):
    """The count on a card is the notifications plugin's per-sender export (`bingux.notifications.apps`), asked for when the switcher
    starts and again on each `bingux.notifications.changed`; the switcher reads no history file. The strip is up when the
    notification arrives, so the card changes under the person's eyes, whichever plugin started first."""
    session = start(notifications=True, notifications_first=notifications_first)
    baseline, box, shot, _ = open_strip(session, "count-before")
    assert badge_pixels(shot, box) <= 3, "a badge is drawn before any notification came"
    notify(session, "Hello", app="blue", entry="blue")
    session.wait_until(
        lambda: badge_pixels(session.capture(), strip_box(session, baseline) or box) >= 40,
        20,
        "the notification badge on the blue window's card",
    )
    session.screenshot("count-after")
    release_alt(session)
    session.wait_until(lambda: status(session)["active"] is False, 10, "the session to end on the release of Alt")
    session.log_report().assert_clean()


# ---- what a card says of its window ---------------------------------------------------------------------------------------------

HEADER_HEIGHT, GRID_GAP, CARD_PADDING, CARD_MIN_WIDTH, ICON_SLOT = 24, 4, 8, 124, 24


def header_boxes(picture):
    """Where the card's header is, from where its picture is: `(icon, title)` boxes. The header is `HEADER_HEIGHT` tall and ends
    `GRID_GAP` above the picture; it starts one `CARD_PADDING` in from the card's left edge, and a card is its picture and twice
    that padding wide, at least `CARD_MIN_WIDTH`, with the picture in its middle (`crates/ui/src/desktop/switcher.rs`)."""
    left, top, right, _ = picture
    width = right - left
    card = max(CARD_MIN_WIDTH, width + 2 * CARD_PADDING)
    start = left - (card - width) // 2 + CARD_PADDING
    band = (top - GRID_GAP - HEADER_HEIGHT, top - GRID_GAP)
    icon = (start, band[0], start + ICON_SLOT, band[1])
    title = (start + ICON_SLOT + 8, band[0], start + card - 2 * CARD_PADDING, band[1])
    return icon, title


def card_icon_is(shot, box, rgb) -> bool:
    """Whether the middle of the icon's slot is the flat colour of the application's icon file."""
    left, top, right, bottom = box
    x, y = (left + right) // 2, (top + bottom) // 2
    patch = shot.pixels[y - 5 : y + 5, x - 5 : x + 5, :3].astype(np.int16)
    return bool((np.abs(patch - np.array(rgb)).max(axis=2) <= 40).mean() >= 0.9)


def card_title_ink(shot, box) -> tuple[int, int]:
    """How many pixels of the title's box differ strongly from its background (the median colour of the box), and how many
    columns they span: text has some of both, an empty header none."""
    left, top, right, bottom = box
    region = shot.pixels[top:bottom, left:right, :3].astype(np.int16)
    background = np.median(region.reshape(-1, 3), axis=0)
    ink = np.abs(region - background).max(axis=2) > 90
    columns = np.nonzero(ink.any(axis=0))[0]
    return int(ink.sum()), (int(columns.max() - columns.min()) + 1 if len(columns) else 0)


def assert_cards_say_their_windows(shot, pictures, what: str, icons: bool = True) -> None:
    """Every card has some text for a title and, when `icons`, its application's icon. A first picture is checked for titles only:
    an icon image decodes asynchronously, so it may land a frame later."""
    assert set(pictures) == set(APP_ICONS), f"{what}: a picture of each window: found {sorted(pictures)}"
    for name, picture in pictures.items():
        icon, title = header_boxes(picture)
        assert not icons or card_icon_is(shot, icon, APP_ICONS[name]), (
            f"{what}: the {name} card has not its icon {APP_ICONS[name]} (its slot {icon} is "
            f"{shot.mean_colour(icon)} on average)"
        )
        count, span = card_title_ink(shot, title)
        assert count >= 20 and span >= 8, (
            f"{what}: the {name} card has no title ({count} px of text over {span} columns)"
        )


def test_every_card_has_its_icon_and_title_when_the_strip_first_shows(start):
    """The first picture that has the strip in it already has each card's application icon and its window's title, and the
    strip does not change in the cards' headers afterwards."""
    session = start(apps=True)
    first: list = []
    _, _, settled, pictures = open_strip(session, "first-show", first=first)
    assert_cards_say_their_windows(settled, pictures, "the settled strip")
    assert_cards_say_their_windows(first[0], pictures, "the first picture of the strip", icons=False)
    release_alt(session)


def test_a_strip_that_comes_again_has_its_icons_and_titles(start):
    """The strip's tree is kept between strips: a strip opened again for the same windows, with the same choice or with another,
    draws its headers into its new buffer as the first did."""
    session = start(apps=True)
    for number in range(3):
        first: list = []
        baseline, box, settled, pictures = open_strip(session, f"again-{number}", first=first)
        assert_cards_say_their_windows(settled, pictures, f"strip {number + 1}")
        assert_cards_say_their_windows(first[0], pictures, f"the first picture of strip {number + 1}", icons=False)
        if number == 1:
            # The next strip starts with another window chosen than this one ends with.
            step(session)
        release_alt(session)
        wait_gone(session, baseline, box)


def test_a_strip_opened_while_the_last_one_fades_is_whole(start):
    """A tap of Alt+Tab, and another before the 100 ms fade of the first has ended: both strips share the root, and the second is
    drawn whole."""
    session = start(apps=True)
    baseline = session.settled()
    key_chord_open(session)
    wait_strip(session, baseline)
    session.key_up("Alt_L", settle=0.0)
    session.key_down("Alt_L", settle=0.0)
    session.key_tap("Tab", settle=0.0)
    session.wait_until(lambda: status(session)["shown"], 10, "the second strip")
    shot = session.settled()
    box = strip_box(session, baseline, shot)
    assert box is not None
    try:
        session.wait_until(
            lambda: len(picture_boxes(session.capture(), strip_box(session, baseline) or box)) == 3,
            15,
            "a picture of each window in the second strip",
            interval=0.4,
        )
    except TimeoutError:
        late = session.screenshot("overlap-timeout")
        found = sorted(picture_boxes(late, strip_box(session, baseline) or box))
        raise AssertionError(f"the second strip has pictures of {found} only: {status(session)}") from None
    shot = session.screenshot("overlap")
    assert_cards_say_their_windows(
        shot, picture_boxes(shot, strip_box(session, baseline, shot) or box), "the second strip"
    )
    release_alt(session)


# ---- the order of the cards ------------------------------------------------------------------------------------------------------


def click_window(session: Session, name: str) -> None:
    """A real click on a place where the window of the colour `name` is on the screen."""
    pixels = session.capture().pixels[..., :3].astype(np.int16)
    ys, xs = np.nonzero(np.abs(pixels - np.array(COLOURS[name])).max(axis=2) <= 6)
    assert len(xs), f"no {name} window to click on"
    nearest = int(np.argmin((xs - np.median(xs)) ** 2 + (ys - np.median(ys)) ** 2))
    session.click(int(xs[nearest]), int(ys[nearest]))


def open_session(session: Session) -> dict:
    """Alt+Tab (Alt stays down) and what the session lists: `status`, once the session is open."""
    key_chord_open(session)
    return session.wait_until(lambda: status(session) if status(session)["active"] else None, 10, "a session to open")


def end_session(session: Session) -> None:
    release_alt(session)
    session.wait_until(lambda: status(session)["active"] is False, 10, "the session to end on the release of Alt")


def test_the_cards_follow_the_windows_used_last_and_the_one_before_is_chosen(start):
    """Most recently used first, as the focus has moved by real clicks and by Alt+Tab itself, with the window used before the
    current one chosen by the first Tab."""
    session = start()
    click_window(session, "red")
    session.wait_until(lambda: focused(session) == "red", 10, "a click to focus red")
    opened = open_session(session)
    assert opened["windows"] == ["red", "blue", "green"], opened
    assert opened["selected"] == "blue"
    end_session(session)
    session.wait_until(lambda: focused(session) == "blue", 10, "the choice to take focus")
    opened = open_session(session)
    assert opened["windows"] == ["blue", "red", "green"], opened
    assert opened["selected"] == "red", "Alt+Tab twice goes back to the window left"
    step(session)
    assert status(session)["selected"] == "green"
    end_session(session)
    session.wait_until(lambda: focused(session) == "green", 10, "the choice to take focus")
    opened = open_session(session)
    assert opened["windows"] == ["green", "blue", "red"], opened
    assert opened["selected"] == "blue"
    session.key_tap("Escape", settle=0.3)
    end_session(session)
    assert focused(session) == "green", "Escape changes nothing"
    assert open_session(session)["windows"] == ["green", "blue", "red"], "and the order is as it was"
    end_session(session)


def test_quick_taps_of_alt_tab_go_back_and_forth_between_two_windows(start):
    """Each tap uses the window the one before left: four quick taps end where they began, however soon the next follows the
    last."""
    session = start(windows=("red", "green"))
    assert focused(session) == "green"
    for _ in range(4):
        session.key_down("Alt_L", settle=0.0)
        session.key_tap("Tab", settle=0.03)
        session.key_up("Alt_L", settle=0.05)
    session.wait_until(lambda: status(session)["active"] is False, 10, "the last tap to end")
    session.wait_until(lambda: focused(session) == "green", 10, "four taps to end on green")
    opened = open_session(session)
    assert opened["windows"] == ["green", "red"] and opened["selected"] == "red", opened
    end_session(session)


def test_a_window_that_closed_is_not_listed_and_a_window_that_opened_comes_first(start):
    session = start()
    blue = next(window for window in session.windows() if window["title"] == "blue")
    session.close_window(blue)
    session.wait_until(lambda: "blue" not in [window["title"] for window in session.windows()], 10, "blue to close")
    session.wait_until(lambda: focused(session) in ("red", "green"), 10, "a window to take the focus")
    current = focused(session)
    other = "red" if current == "green" else "green"
    opened = open_session(session)
    assert opened["windows"] == [current, other], opened
    assert opened["selected"] == other
    end_session(session)
    # Ending the session on the chosen window moved the focus to it.
    session.wait_until(lambda: focused(session) == other, 10, "the choice to take focus")
    open_window(session, "blue")
    opened = open_session(session)
    assert opened["windows"][:2] == ["blue", other], (
        "the window that opened has the focus, the one used before it is next"
    )
    assert opened["selected"] == other
    end_session(session)


MAGENTA = (255, 0, 255)  # no window's colour, and no part of the strip's chrome
MAGENTA_ICON = (
    '<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48"><rect width="48" height="48" fill="#ff00ff"/></svg>'
)
# An entry that no window's app id names: its file id is not `red`, and its name is not either. Its `StartupWMClass` is the class the
# red window carries, so the lookup finds it by that (`heuristicLookup`), and the card shows the entry's icon.
CLASS_ENTRY = "[Desktop Entry]\nType=Application\nName=Magenta Viewer\nExec=true\nIcon=bx-magenta\nStartupWMClass=red\n"


def magenta_pixels(shot, box) -> int:
    left, top, right, bottom = box
    region = shot.pixels[top:bottom, left:right, :3].astype(np.int16)
    return int((np.abs(region - np.array(MAGENTA)).max(axis=2) <= 40).sum())


def test_a_windows_card_takes_the_icon_of_the_entry_that_names_its_class(start):
    """A window's app id is its class. An entry that lists it as `StartupWMClass` gives the card its icon, though the entry's id and
    name are other words; the strip is opened with Alt+Tab, the keys a person presses."""
    session = start(
        windows=("red", "green"),
        files={
            ".local/share/applications/magenta-viewer.desktop": CLASS_ENTRY,
            ".local/share/icons/hicolor/scalable/apps/bx-magenta.svg": MAGENTA_ICON,
        },
    )
    baseline, box, shot, pictures = open_strip(session, "startup-class")
    assert sorted(pictures) == ["green", "red"], pictures
    # The header's icon is 24 px square: a card whose application has no entry shows the generic icon and none of this colour.
    session.wait_until(
        lambda: magenta_pixels(session.capture(), strip_box(session, baseline) or box) >= 300,
        20,
        "the magenta icon of the entry in the red window's card",
    )
    release_alt(session)
    session.wait_until(lambda: status(session)["active"] is False, 10, "the session to end on the release of Alt")
    session.log_report().assert_clean()
