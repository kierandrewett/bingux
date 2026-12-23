"""The plugins desktop boots: Gnoblin, then the shell's plugins drawing the wallpaper, the bar, the dock and, for a new person, the
introduction card.

This is what `test_boot.py` proved of the QML shell, as a whole desktop of the plugins that replaced it: the wallpaper, `top-bar`,
`dock` and `window-tools` together, in one Gnoblin session at 1280x720. Each plugin's own file proves its surface in detail
(`test_top_bar.py`, `test_dock.py`, `test_wallpaper.py`, `test_window_tools.py`); what only a whole boot shows is here: that
they all come up together, in the places they reserve, with no error line in any log.

The last tests are what the plugins desktop does with a fullscreen window, in place of `test_fullscreen_chrome.py`: see "a fullscreen
window" below.

The wallpaper is a solid picture (`bxdesktop.backdrop`), so anything drawn over it is found as what is not that colour.
"""

from __future__ import annotations

import json
import re
import time

import pytest
from bxdesktop import Session, backdrop
from bxdesktop.imaging import OcrUnavailable
from bxdesktop.kdl import Block, SessionConfig, native_plugin

pytestmark = pytest.mark.needs_gnoblin

WIDTH, HEIGHT = 1280, 720
BAR = 32
DOCK = 104  # the room the dock reserves along the bottom edge (design/surfaces/dock.md)
PINNED = ("alpha", "beta")

DESKTOP_ENTRY = (
    "[Desktop Entry]\nType=Application\nName={title}\nExec=foot -a {name} -T {name} sleep 600\n"
    "Icon=utilities-terminal\nStartupWMClass={name}\n"
)


def home_files(home: str, existing_user: bool) -> dict[str, bytes | str]:
    """A person who has used the desktop before has a preferences file with the picture and the pinned apps. Without one the
    first-login card shows (and the wallpaper has no picture)."""
    if not existing_user:
        return {}
    pinned = ", ".join(f'"{name}"' for name in PINNED)
    return {
        ".config/bingux/bingux.toml": (
            f'[desktop]\nwallpaper = "{home}/{backdrop.PICTURE}"\n'
            f"[desktop.dock_apps]\npinned_apps = [{pinned}]\norder = [{pinned}]\n"
        ),
        **{
            f".local/share/applications/{name}.desktop": DESKTOP_ENTRY.format(name=name, title=name.capitalize())
            for name in PINNED
        },
        **backdrop.HOME_FILES,
    }


@pytest.fixture
def start(request, plugin_stack, artifact_root):
    """A function that starts the desktop; every session it made is stopped afterwards."""
    sessions: list[Session] = []

    def start(existing_user: bool, safe_areas: bool = True) -> Session:
        libraries = {
            name: plugin_stack.shell_plugin(f"bingux-shell-{name}")
            for name in ("top-bar", "dock", "window-tools", "search")
        }
        missing = [name for name, library in libraries.items() if library is None]
        if missing:
            pytest.skip(f"not built: {', '.join(missing)} (`cargo build --manifest-path shell/Cargo.toml`)")
        config = SessionConfig(
            renderer=request.config.getoption("--renderer"),
            plugins=(
                Block("safe-areas", switch=safe_areas),
                backdrop.plugin(plugin_stack),
                *(
                    native_plugin(
                        name, library, **({"bar_height": BAR, "dock_clearance": DOCK} if name == "search" else {})
                    )
                    for name, library in libraries.items()
                ),
            ),
        )
        label = f"shell-{request.node.name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
        )
        session.home_files = home_files(session.home, existing_user)
        sessions.append(session)
        session.start()
        output = session._objects("output")[0]["id"]
        session.gnoblinctl("output", "call", str(output), "apply", f"mode={WIDTH}x{HEIGHT}@60.000", "scale=1")
        session.relayout()
        session.wait_until(
            lambda: len(plugins_of(session)) == 5 and all(row["state"] == "running" for row in plugins_of(session)),
            30,
            "the plugins of the shell to run",
        )
        return session

    yield start
    for session in sessions:
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


def plugins_of(session: Session) -> list[dict]:
    names = {"top-bar", "dock", "window-tools", "search", "wallpaper"}
    return [row for row in session._gnoblin_json("plugin", "list") if row["name"] in names]


def test_gnoblin_answers_on_its_control_socket_with_one_virtual_monitor(start):
    session = start(existing_user=True)
    assert "pong" in session.gnoblinctl("ping")
    outputs = session._objects("output")
    assert len(outputs) == 1, outputs
    assert session.size == (0, 0, WIDTH, HEIGHT)


def test_the_shell_draws_its_bar_and_dock_where_a_desktop_has_them_over_the_wallpaper(start):
    session = start(existing_user=True)
    session.wait_until(lambda: not session.capture().is_blank((0, 0, WIDTH, BAR)), 30, "the bar to be drawn")
    shot = session.settled()
    session.screenshot("boot")
    assert shot.size == (WIDTH, HEIGHT)
    assert (
        shot.mean_colour((WIDTH // 2 - 100, HEIGHT // 2 - 100, WIDTH // 2 + 100, HEIGHT // 2 + 100))
        == backdrop.WALLPAPER
    )
    # The bar is the first BAR rows, the whole width; under it the wallpaper shows.
    assert not shot.is_blank((0, 0, WIDTH, BAR))
    assert shot.is_blank((0, BAR + 4, WIDTH, HEIGHT - DOCK - 4)), "something besides the bar and the dock is drawn"
    # The dock is in the middle of the bottom edge and ends in the room it reserves.
    centre = WIDTH // 2
    assert not shot.is_blank((centre - 100, HEIGHT - DOCK + 12, centre + 100, HEIGHT - 12)), "the dock is drawn"
    assert shot.is_blank((0, HEIGHT - 12, 200, HEIGHT)), "the dock is a card in the middle, not a strip"
    session.log_report().assert_clean()


def test_the_bar_has_its_search_clock_and_indicator_regions_drawn_and_the_clock_shows_a_time(start):
    session = start(existing_user=True)
    session.wait_until(lambda: not session.capture().is_blank((0, 0, WIDTH, BAR)), 30, "the bar to be drawn")
    shot = session.settled()
    search, clock, indicators = (
        (0, 0, 60, BAR),
        (WIDTH // 2 - 140, 0, WIDTH // 2 + 140, BAR),
        (WIDTH - 200, 0, WIDTH, BAR),
    )
    for name, region in (("search button", search), ("clock", clock), ("indicators", indicators)):
        assert shot.distinct_colours(region) > 3, f"the bar's {name} region is flat"
    try:
        text = shot.text(clock, scale=4)
    except OcrUnavailable as error:
        pytest.skip(str(error))
    assert re.search(r"\d{1,2}:\d{2}", text), f"no time in the bar's clock region: {text!r}"


def test_a_window_keeps_clear_of_the_room_the_bar_and_the_dock_reserve(start):
    session = start(existing_user=True)
    session.wait_until(lambda: not session.capture().is_blank((0, 0, WIDTH, BAR)), 30, "the bar to be drawn")
    client = session.launch(["foot", "-a", "boot-window", "-T", "boot-window", "sleep", "600"], title="boot-window")
    try:
        session.wait_until(
            lambda: session.windows() and session.windows()[0]["y"] >= BAR, 10, "the window to be placed"
        )
        window = session.windows()[0]
        assert window["y"] >= BAR, window
        assert window["y"] + window["height"] <= HEIGHT - DOCK, window
    finally:
        client.close()


def test_a_new_person_sees_the_introduction_card_once_the_desktop_is_up(start):
    session = start(existing_user=False)
    session.wait_until(
        lambda: json.loads(
            next(
                iter(
                    json.loads(session.gnoblinctl("--json", "plugin", "call", "window-tools::intro", "status")).values()
                )
            )
        )["open"],
        30,
        "the introduction card to open",
    )
    session.settled()
    shot = session.screenshot("introduction")
    assert not shot.is_blank((WIDTH // 2 - 200, HEIGHT // 2 - 150, WIDTH // 2 + 200, HEIGHT // 2 + 150)), (
        "the card is drawn"
    )
    session.log_report().assert_clean()


# ---- a fullscreen window ---------------------------------------------------------------------------------------------------
#
# What the plugins desktop does with a fullscreen window, which the QML shell's `test_fullscreen_chrome.py` handled by a reveal:
# the QML shell put its bar and dock under the window and raised them (and a surface to take the dismissing click) on a Super tap.
# Here the bar and the dock are layer-shell surfaces of the `top` band, which Gnoblin keeps above a fullscreen window (design/surfaces/
# search.md, "Not ported": "Gnoblin orders them by band"), so there is nothing to reveal and nothing to dismiss:
#
# * the bar and the dock stay drawn over a fullscreen window, always;
# * search opens over it on a Super tap and closes on Escape, and the bar and the dock stay as they were;
# * no press is taken to end a reveal: a click into the window reaches it the first time.
#
# The client is foot with mouse tracking on, so a press that reaches the window shows up in a file.

CLICK_TARGET = (640, 400)
# foot writes a mouse press as `ESC [ < button ; column ; row M` once an application turns tracking on.
PRESS = re.compile(r"\x1b\[<0;\d+;\d+M")
TRACK_AND_LOG = "printf '\\033[?1000h\\033[?1006h'; stty raw -echo; cat >> /tmp/{name}.clicks"
BAR_BOX = (200, 2, 400, BAR - 2)
DOCK_BOX = (WIDTH // 2 - 60, HEIGHT - 80, WIDTH // 2 + 60, HEIGHT - 30)


def launch_foot(session: Session, name: str, *, fullscreen: bool):
    argv = [
        "foot", *(["--fullscreen"] if fullscreen else []), "-T", name, "-o", "colors.background=ffffff",
        "sh", "-c", TRACK_AND_LOG.format(name=name),
    ]  # fmt: skip
    client = session.launch(argv, title=name)
    if fullscreen:
        session.wait_until(
            lambda: next(w for w in session.windows() if w["title"] == name)["width"] == WIDTH,
            10,
            f"{name} to fill the output",
        )
    time.sleep(1.0)
    return client


def clicks(session: Session, name: str) -> str:
    path = session.root / "tmp" / f"{name}.clicks"
    return path.read_text(errors="replace") if path.exists() else ""


def chrome_over(session: Session):
    """A screenshot, and whether the bar and the dock show over the window: the window is white, they are not."""
    shot = session.capture()
    return shot, all(max(shot.mean_colour(box)) < 200 for box in (BAR_BOX, DOCK_BOX))


def test_the_bar_and_the_dock_stay_drawn_over_a_fullscreen_window(start):
    session = start(existing_user=True)
    session.wait_until(lambda: not session.capture().is_blank((0, 0, WIDTH, BAR)), 30, "the bar to be drawn")
    launch_foot(session, "fs-chrome", fullscreen=True)
    shot = session.screenshot("fullscreen")
    assert min(shot.mean_colour((560, 300, 720, 400))) > 240, "the window fills the middle of the output"
    assert chrome_over(session)[1], "the bar or the dock is under the fullscreen window"
    session.log_report().assert_clean()


def test_search_opens_over_a_fullscreen_window_and_the_bar_and_the_dock_stay(start):
    session = start(existing_user=True)
    session.wait_until(lambda: not session.capture().is_blank((0, 0, WIDTH, BAR)), 30, "the bar to be drawn")
    launch_foot(session, "fs-search", fullscreen=True)
    before = session.settled()
    session.key("Super_L")
    # The card is dark over the white window, in the middle above the dock (660 px wide).
    card = (WIDTH // 2 - 300, BAR + 150, WIDTH // 2 + 300, BAR + 300)
    session.wait_until(
        lambda: session.capture().changed_fraction(before, card) > 0.2, 10, "search to open over the window"
    )
    assert chrome_over(session)[1], "opening search put the bar or the dock under the window"
    session.screenshot("fullscreen-search")
    session.key("Escape")
    session.wait_until(lambda: session.capture().changed_fraction(before, card) < 0.01, 10, "search to close")
    assert chrome_over(session)[1], "closing search put the bar or the dock under the window"
    assert not PRESS.search(clicks(session, "fs-search")), "a key reached the window as a mouse press"
    session.log_report().assert_clean()


def test_a_click_into_a_fullscreen_window_reaches_it_the_first_time_and_the_chrome_stays(start):
    session = start(existing_user=True)
    session.wait_until(lambda: not session.capture().is_blank((0, 0, WIDTH, BAR)), 30, "the bar to be drawn")
    launch_foot(session, "fs-click", fullscreen=True)
    session.key("Super_L")
    time.sleep(1.0)
    session.key("Super_L")  # open and shut: nothing is left to end
    time.sleep(1.0)
    session.move(*CLICK_TARGET)
    session.click(settle=0.3)
    session.wait_until(lambda: PRESS.search(clicks(session, "fs-click")), 5, "the first click to reach the window")
    assert chrome_over(session)[1]
    session.screenshot("fullscreen-clicked")


def test_a_window_that_is_not_fullscreen_gets_its_first_click_after_search_closed(start):
    session = start(existing_user=True)
    session.wait_until(lambda: not session.capture().is_blank((0, 0, WIDTH, BAR)), 30, "the bar to be drawn")
    launch_foot(session, "plain", fullscreen=False)
    session.key("Super_L")
    time.sleep(1.0)
    session.key("Super_L")
    time.sleep(1.0)
    window = next(w for w in session.windows() if w["title"] == "plain")
    session.click(window["x"] + window["width"] // 2, window["y"] + window["height"] // 2)
    session.wait_until(lambda: PRESS.search(clicks(session, "plain")), 5, "the first click to reach the window")


@pytest.mark.parametrize(
    "safe_areas",
    [
        pytest.param(
            True,
            id="safe-areas",
            # A Gnoblin race (gnoblin#898, fixed by gnoblin#900): a window that asks for fullscreen before its first commit is
            # answered with the output's rectangle, then the layout places it in the work area unless the fullscreen answer
            # comes last. The order differs from run to run, so the test passes in some runs: not strict. Drop the mark when
            # the Gnoblin this repository builds against has #900.
            marks=pytest.mark.xfail(
                strict=False,
                reason=(
                    "gnoblin#898: with `safe-areas` on (gnoblin/bingux.kdl), a window that opens fullscreen can be placed in the"
                    " work area (y=60 under the bar) instead of covering its output; the wallpaper then shows under the bar."
                    " Screenshot: shell-test_a_fullscreen_window_covers_the_whole_output[safe-areas]/screenshots/"
                    "001-fullscreen-cover.png in the run's artifacts; the window as `gnoblinctl window list` has it is in the"
                    " assertion message"
                ),
            ),
        ),
        pytest.param(False, id="no-safe-areas"),
    ],
)
def test_a_fullscreen_window_covers_the_whole_output(start, safe_areas):
    session = start(existing_user=True, safe_areas=safe_areas)
    session.wait_until(lambda: not session.capture().is_blank((0, 0, WIDTH, BAR)), 30, "the bar to be drawn")
    launch_foot(session, "fs-cover", fullscreen=True)
    window = next(w for w in session.windows() if w["title"] == "fs-cover")
    shot = session.screenshot("fullscreen-cover")
    # Under the bar the window is white; the wallpaper (orange) must not show between them.
    gap = shot.mean_colour((0, BAR + 2, WIDTH, BAR + 20))
    assert min(gap) > 240, f"the wallpaper shows under the bar: {window}, {gap}"
