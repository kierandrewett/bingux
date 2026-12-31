"""Snap assist of the Bingux shell in a real Gnoblin session (design/surfaces/snap-zones.md).

Each test starts a headless Gnoblin with the `bingux-snap-zones` plugin and the window frames, and drags a foot terminal by its titlebar with the
real virtual pointer. What a drop does is read back from the compositor (the window's place), what the plugin shows from screenshots taken
while the button is still down. They run on both renderers (`--renderer software` and `gles`).

Gnoblin's own tiling of a drop on an edge is off (`window-state { edge-tiling false }`, as in `gnoblin/bingux.kdl`): the plugin's edges are
the ones a drop uses.
"""

from __future__ import annotations

import time

import pytest
from bxdesktop import Session
from bxdesktop.kdl import Block, SessionConfig, native_plugin

pytestmark = [pytest.mark.needs_gnoblin]

FRAME = 33
GAP = 8
# The colour of the terminal's background in the tests that watch a motion, and how long the motion of a snap lasts there.
GREEN = (0x20, 0xA0, 0x60)
MOTION_MS = 1000


@pytest.fixture
def binaries(plugin_stack):
    frames = plugin_stack.shell_plugin("bingux-shell-window-frames")
    snap = plugin_stack.shell_plugin("bingux-shell-snap-zones")
    if frames is None or snap is None:
        pytest.skip(
            "bingux-shell-window-frames or bingux-shell-snap-zones is not built:"
            " `cargo build --manifest-path shell/Cargo.toml -p bingux-shell-window-frames -p bingux-shell-snap-zones`"
            " and set BINGUX_SHELL_TARGET"
        )
    return frames, snap


@pytest.fixture
def start(request, plugin_stack, artifact_root, binaries):
    frames, snap = binaries
    sessions: list[Session] = []

    def start(*, motion: bool = False, label: str | None = None) -> Session:
        plugins = (
            native_plugin("bingux-window-frames", frames),
            native_plugin("snap-zones", snap, inner_gap=GAP, outer_gap=GAP),
        )
        blocks = (
            Block(
                "window-state",
                (("edge-tiling", False), ("maximize-motion", motion), ("maximize-duration", MOTION_MS)),
            ),
        )
        config = SessionConfig(renderer=request.config.getoption("--renderer"), plugins=plugins, blocks=blocks)
        name = f"snap-zones-{label or request.node.name}"
        session = Session(
            plugin_stack,
            artifact_root / name,
            name=name,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            env={
                "BINGUX_COLOR_SCHEME": "prefer-dark",
                "BINGUX_ACCENT": "blue",
                "BINGUX_REDUCED_MOTION": "" if motion else "1",
            },
        )
        sessions.append(session)
        session.start()
        session.wait_until(lambda: plugin_state(session, "snap-zones") == "running", 30, "the snap-zones plugin to run")
        return session

    yield start
    for session in sessions:
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


def plugin_state(session: Session, name: str) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == name), {}).get("state")


def open_terminal(session: Session, name: str = "snap", background: str | None = None):
    """A foot terminal named `name`, in the middle of the screen, with a plain `background` (hex) when a test looks for it."""
    colours = ["-o", f"colors.background={background}", "-o", "colors.alpha=1"] if background else []
    client = session.launch(
        ["foot", "-T", name, "-a", name, "-W", "50x14", "-o", "resize-by-cells=no", *colours, "sleep", "600"],
        title=name,
    )
    session.wait_until(
        lambda: next((w for w in session.windows() if w["id"] == client.window["id"] and w.get("focused")), None),
        10,
        f"{name} to take focus",
    )
    time.sleep(1.5)
    return client


def window_now(session: Session, client) -> dict:
    return next(window for window in session.windows() if window["id"] == client.window["id"])


def rect(window: dict) -> tuple[int, int, int, int]:
    return int(window["x"]), int(window["y"]), int(window["width"]), int(window["height"])


def title_point(window: dict) -> tuple[int, int]:
    """A point on the window's titlebar, left of its middle."""
    return int(window["x"] + window["width"] / 3), int(window["y"] - FRAME + 16)


def wait_rect(session, client, want: tuple[int, int, int, int], what: str, tolerance: int = GAP):
    """The window once it is within `tolerance` pixels of `want` on every side: the frame takes room the content does not."""

    def near():
        window = window_now(session, client)
        got = rect(window)
        return window if all(abs(a - b) <= tolerance for a, b in zip(got, want, strict=True)) else None

    return session.wait_until(near, 10, what)


def screen(session: Session) -> tuple[int, int]:
    _, _, width, height = session.size
    return int(width), int(height)


def test_a_drop_on_the_left_edge_tiles_the_window_to_the_left_half(start):
    session = start()
    width, height = screen(session)
    client = open_terminal(session)
    session.drag(title_point(window_now(session, client)), (2, height // 2), steps=12)
    # The frame's titlebar is above the content: the content is the half less the gap, the frame and the gap above it.
    wait_rect(
        session, client, (GAP, GAP + FRAME, width // 2 - GAP - GAP // 2, height - 2 * GAP - FRAME), "the left half"
    )


def test_a_drop_on_the_right_edge_tiles_to_the_right_half(start):
    session = start()
    width, height = screen(session)
    client = open_terminal(session)
    session.drag(title_point(window_now(session, client)), (width - 2, height // 2), steps=12)
    wait_rect(
        session,
        client,
        (width // 2 + GAP // 2, GAP + FRAME, width // 2 - GAP - GAP // 2, height - 2 * GAP - FRAME),
        "the right half",
    )


def test_a_drop_in_a_corner_tiles_to_a_quarter(start):
    session = start()
    width, height = screen(session)
    client = open_terminal(session)
    session.drag(title_point(window_now(session, client)), (width - 2, height - 2), steps=12)
    wait_rect(
        session,
        client,
        (
            width // 2 + GAP // 2,
            height // 2 + GAP // 2 + FRAME,
            width // 2 - GAP - GAP // 2,
            height // 2 - GAP - GAP // 2 - FRAME,
        ),
        "the bottom right quarter",
    )


def test_a_drop_on_the_top_edge_maximises_the_window(start):
    session = start()
    width, height = screen(session)
    client = open_terminal(session)
    session.drag(title_point(window_now(session, client)), (width // 2, 2), steps=12)
    wait_rect(session, client, (0, FRAME, width, height - FRAME), "the maximised window", tolerance=2)


def test_the_card_of_layouts_tiles_a_drop_on_a_tile_to_that_tile_of_the_work_area(start):
    session = start()
    width, height = screen(session)
    client = open_terminal(session)
    # The card is 592 wide with its first miniature 12 px in; its second tile starts 52 px along the miniature and is 52 wide.
    card_left = width // 2 - 296
    session.drag(title_point(window_now(session, client)), (width // 2, 40), steps=12, release=False)
    time.sleep(0.6)
    shot = session.screenshot("card-open")
    session.move(card_left + 12 + 52 + 20, 40 + 12 + 20, settle=0.4)
    session.screenshot("card-on-tile")
    session.release()
    wait_rect(
        session,
        client,
        (width // 2 + GAP // 2, GAP + FRAME, width // 2 - GAP - GAP // 2, height - 2 * GAP - FRAME),
        "the right half by the card",
    )
    assert shot is not None


def test_a_drag_that_ends_in_the_middle_of_the_screen_tiles_nothing(start):
    session = start()
    client = open_terminal(session)
    before = rect(window_now(session, client))
    session.drag(
        title_point(window_now(session, client)), (title_point(window_now(session, client))[0] + 60, 300), steps=10
    )
    time.sleep(0.8)
    after = rect(window_now(session, client))
    assert after[2:] == before[2:], f"the window kept its size: {before} then {after}"


def widths_shown(session: Session, act, seconds: float = 2.0) -> list[int]:
    """The width of the green terminal in every frame the compositor presents while `act()` runs and for `seconds` after it.

    The tree holds a motion's end from its first turn and the compositor draws the window's picture along the curve, so the sizes in
    between are in the frames and not in the window list."""
    recorder = session.frame_recorder()
    recorder.start()
    act()
    time.sleep(seconds)
    sizes = []
    shots = [frame.shot for frame in recorder.stop()]
    # A loaded machine presents few frames and none once the window is at rest: the picture the window ends on is read last.
    shots.append(session.capture())
    for shot in shots:
        box = shot.find_colour(GREEN)
        if box is not None:
            sizes.append(box[2] - box[0])
    return sizes


def test_the_snap_to_an_edge_grows_along_the_motion_of_a_maximise_when_it_is_on(start):
    session = start(motion=True)
    width, height = screen(session)
    client = open_terminal(session, background="20a060")
    began = rect(window_now(session, client))[2]
    session.drag(title_point(window_now(session, client)), (2, height // 2), steps=12, release=False)
    time.sleep(0.5)
    sizes = widths_shown(session, lambda: session.release(settle=0.0))
    final = width // 2 - GAP - GAP // 2
    low, high = sorted((began, final))
    assert any(low + 2 < size < high - 2 for size in sizes), (
        f"a frame shows a size between {began} and {final} on the way: {sizes}"
    )
    assert all(later >= earlier - 2 for earlier, later in zip(sizes, sizes[1:], strict=False)), (
        f"each frame at least as wide as the one before: {sizes}"
    )
    assert abs(sizes[-1] - final) <= 2, f"the last frame is the tile's width {final}: {sizes}"
    wait_rect(session, client, (GAP, GAP + FRAME, final, height - 2 * GAP - FRAME), "the left half after the motion")


def test_a_drop_on_the_top_edge_maximises_over_the_motion_when_it_is_on(start):
    session = start(motion=True)
    width, height = screen(session)
    client = open_terminal(session, background="20a060")
    began = rect(window_now(session, client))[2]
    session.drag(title_point(window_now(session, client)), (width // 2, 2), steps=12, release=False)
    time.sleep(0.5)
    sizes = widths_shown(session, lambda: session.release(settle=0.0))
    assert any(began + 2 < size < width - 2 for size in sizes), (
        f"a frame shows a size between {began} and {width} on the way: {sizes}"
    )
    assert all(later >= earlier - 2 for earlier, later in zip(sizes, sizes[1:], strict=False)), (
        f"each frame at least as wide as the one before: {sizes}"
    )
    assert abs(sizes[-1] - width) <= 2, f"the last frame fills the work area: {sizes}"
    wait_rect(session, client, (0, FRAME, width, height - FRAME), "the maximised window", tolerance=2)
