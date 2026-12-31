"""The blur behind the top bar and behind a card, in a real Gnoblin session (design/shell.md, "Look").

Each test starts its own headless Gnoblin with the `wallpaper` and `top-bar` plugins and a private home whose wallpaper is a
picture of hard edges: stripes two logical pixels wide, a step from black to white, and a ramp. What is read is the screenshot.

* With a renderer that draws programs (`--renderer gles` or `vulkan`), the bar and a card show the picture through a blur: their
  pixels are the Gaussian of the picture the blur stands for (a linear fit of the screenshot against it leaves a few levels of
  error, where the unblurred picture leaves tens), and a profile across each edge turns back nowhere and has no step larger than
  the Gaussian's.
* With the software renderer, which draws no program, the bar and a card are opaque: nothing of the picture shows through them.

The Gaussian is the blur plugin's default look: sigma `radius / 2 * sqrt(passes)` = 6 * sqrt(3) logical pixels.

Gnoblin's shader watchdog switches a program off for ten seconds after three frames over 50 ms, and nothing sets that budget. A CPU
rasteriser (Mesa's llvmpipe for GLES, lavapipe for Vulkan) draws the blur of a card in more than 50 ms, so on one the blur is off for
most of a test whatever the host wrote to the nodes, and the screenshot shows the picture behind the bar and the card sharp. A check
that fails after the watchdog struck therefore fails naming it (`watchdog_named`), and the blur is tested on a GPU (`--gpu`).
"""

from __future__ import annotations

import os
import time
from contextlib import contextmanager
from pathlib import Path

import numpy as np
import pytest
from bxdesktop import Session
from bxdesktop.kdl import SessionConfig, native_plugin
from PIL import Image

pytestmark = pytest.mark.needs_gnoblin

BAR_HEIGHT = 32
MODE = "1920x1080@60"
SIGMA = 6.0 * 3.0**0.5  # logical pixels: the blur block's defaults, radius 12 and three passes

# Where the picture's features start, in logical pixels, and their widths: stripes, black, white (so a step), a ramp.
STRIPES, BLACK, WHITE, RAMP = 100, 50, 50, 100
BAR_FEATURES_AT = 60
# The rows of the bar the profiles are read from: clear of the divider along its bottom edge and of the fill's rim.
BAR_ROWS = (6, 26)


def preferences(path: str) -> str:
    return f'[desktop]\nwallpaper = "{path}"\n'


def columns(scale: int, width: int, starts: list[int]) -> np.ndarray:
    """The picture's luma along x at `scale` physical pixels a logical one, 0 to 255: the features begin at each of `starts`."""
    row = np.zeros(width * scale, dtype=np.float64)
    for start in starts:
        x = start
        for at in range(x, x + STRIPES, 4):
            row[at * scale : (at + 2) * scale] = 255
        x += STRIPES + BLACK
        row[x * scale : (x + WHITE) * scale] = 255
        x += WHITE
        ramp = np.linspace(0, 255, RAMP * scale)
        row[x * scale : (x + RAMP) * scale] = ramp
    return row


def make_picture(path: Path, scale: int, width: int, height: int, starts: list[int]) -> Path:
    line = columns(scale, width, starts)
    pixels = np.repeat(line[None, :], height * scale, axis=0).astype(np.uint8)
    path.parent.mkdir(parents=True, exist_ok=True)
    Image.fromarray(np.stack([pixels] * 3, axis=-1)).save(path)
    return path


def gaussian(row: np.ndarray, sigma: float) -> np.ndarray:
    """`row` blurred by a Gaussian of `sigma` samples, the edge clamped."""
    radius = int(np.ceil(sigma * 5))
    kernel = np.exp(-0.5 * (np.arange(-radius, radius + 1) / sigma) ** 2)
    kernel /= kernel.sum()
    padded = np.pad(row, radius, mode="edge")
    return np.convolve(padded, kernel, mode="valid")


def fit(observed: np.ndarray, model: np.ndarray) -> tuple[float, float, float]:
    """The line `observed = slope * model + offset` that fits best, and the root mean square of what it leaves."""
    slope, offset = np.polyfit(model, observed, 1)
    residual = observed - (slope * model + offset)
    return float(slope), float(offset), float(np.sqrt(np.mean(residual**2)))


@pytest.fixture
def binaries(plugin_stack):
    wallpaper = plugin_stack.shell_plugin("bingux-shell-wallpaper")
    bar = plugin_stack.shell_plugin("bingux-shell-top-bar")
    if wallpaper is None or bar is None:
        pytest.skip(
            "bingux-shell-wallpaper or bingux-shell-top-bar is not built: `cargo build --manifest-path shell/Cargo.toml`"
        )
    return wallpaper, bar


@pytest.fixture
def start(request, plugin_stack, artifact_root, binaries):
    sessions: list[Session] = []

    def start(scale: int, starts: list[int]) -> Session:
        wallpaper, bar = binaries
        label = f"blur-{request.node.name}"
        directory = artifact_root / label
        # The mode is 1920x1080 physical, so the output is 1920 / scale logical pixels wide.
        width, height = 1920 // scale, 1080 // scale
        picture = make_picture(directory / "picture.png", scale, width, height, starts)
        # The session sees its own home, not the artifact directory: the picture goes in the home and the preference names it there.
        home = os.environ.get("HOME") or f"/home/{os.environ.get('USER', 'bingux')}"
        session = Session(
            plugin_stack,
            directory,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=SessionConfig(
                renderer=request.config.getoption("--renderer"),
                plugins=(native_plugin("wallpaper", wallpaper), native_plugin("top-bar", bar)),
            ),
            services=(),
            home_files={
                ".config/bingux/bingux.toml": preferences(f"{home}/Pictures/blur.png"),
                "Pictures/blur.png": picture.read_bytes(),
            },
        )
        sessions.append(session)
        session.start()
        session.wait_until(lambda: plugin_state(session, "top-bar") == "running", 30, "the top bar to run")
        output = session._objects("output")[0]["id"]
        session.gnoblinctl("output", "call", str(output), "apply", f"mode={MODE}", f"scale={scale}")
        session.relayout()
        time.sleep(1.5)

        def picture_shown() -> bool:
            # The wallpaper decodes the picture on a worker: until it is done the stage is black.
            block = session.capture().region((starts[0] * scale, 300, (starts[0] + STRIPES) * scale, 360))
            return bool(block.max() - block.min() > 100)

        session.wait_until(picture_shown, 60, "the wallpaper's picture to be drawn")
        return session

    yield start
    for session in sessions:
        session.stop()
        session.assert_ended()


def plugin_state(session: Session, name: str) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == name), {}).get("state")


def is_software(request) -> bool:
    return request.config.getoption("--renderer") == "software"


def profile(shot, scale: int, x0: int, x1: int, rows: tuple[int, int]) -> np.ndarray:
    """The luma of the screenshot along x from `x0` to `x1` logical pixels, the mean of `rows` (logical)."""
    block = shot.region((x0 * scale, rows[0] * scale, x1 * scale, rows[1] * scale)).astype(np.float64)
    return block[..., :3].mean(axis=2).mean(axis=0)


def watchdog_strikes(session: Session) -> list[str]:
    """The lines of Gnoblin's log in which its shader watchdog switched a program off."""
    text = session.log_path("gnoblin.log").read_text(errors="replace")
    return [line.strip() for line in text.splitlines() if "a shader pass took a strike" in line]


@contextmanager
def watchdog_named(session: Session):
    """Fails naming Gnoblin's shader watchdog when the checks inside fail after it switched a program off.

    Neither the session nor the test can set the watchdog's budget, so a renderer that draws the blur slowly shows it for a few
    frames at a time. The failure "the card is not the blur of the picture" would send the reader looking for a defect that is not
    there.
    """
    try:
        yield
    except AssertionError as failure:
        strikes = watchdog_strikes(session)
        if not strikes:
            raise
        pytest.fail(
            f"Gnoblin's shader watchdog switched the blur program off while this test ran ({len(strikes)} strike(s); the last: "
            f"{strikes[-1][-160:]}). A renderer that draws the blur in more than 50 ms a frame, such as llvmpipe or lavapipe, cannot "
            f"show it: run this test with --gpu on a machine with a GPU. The check that failed: {failure}",
            pytrace=False,
        )


@pytest.mark.parametrize("scale", [1, 2])
def test_the_bar_shows_the_picture_through_a_blur_or_not_at_all(request, start, scale):
    session = start(scale, [BAR_FEATURES_AT])
    shot = session.settled()
    session.screenshot("bar")
    width = 1920 // scale
    span = (BAR_FEATURES_AT, BAR_FEATURES_AT + STRIPES + BLACK + WHITE + RAMP)
    seen = profile(shot, scale, *span, BAR_ROWS)
    picture = columns(scale, width, [BAR_FEATURES_AT])[span[0] * scale : span[1] * scale]
    if is_software(request):
        assert seen.max() - seen.min() < 2.0, (
            f"the software bar is opaque, but the picture shows through it by {seen.max() - seen.min():.1f} levels"
        )
        return
    with watchdog_named(session):
        # The blur of the whole row, then the part under the bar's free span: the picture beyond the span is black.
        blurred = gaussian(columns(scale, width, [BAR_FEATURES_AT]), SIGMA * scale)[span[0] * scale : span[1] * scale]
        slope, _, blur_error = fit(seen, blurred)
        _, _, bare_error = fit(seen, picture)
        print(
            f"scale {scale}: against the blur slope {slope:.3f}, error {blur_error:.2f}; against the picture error {bare_error:.2f}"
        )
        assert 0.2 < slope < 0.9, (
            f"the bar's fill is translucent over the blur: the picture comes through by {slope:.2f}"
        )
        assert blur_error < 2.5, (
            f"the bar is not the blur of the picture: it differs by {blur_error:.2f} levels (the picture itself: {bare_error:.2f})"
        )
        assert bare_error > 4 * blur_error, "the bar shows the picture sharp"
        # Smooth: across an edge of the picture no sample turns back, and no step between neighbours is larger than the Gaussian's by
        # more than the noise of the 8-bit pictures the blur is made through. A window holds one edge and nothing else that
        # moves the profile: 20 logical pixels each side of the white block's rising edge, and 12 each side of its falling edge,
        # a cliff to black, which the ramp after it turns back up about 16 px on.
        rising = (STRIPES + BLACK) * scale
        falling = (STRIPES + BLACK + WHITE) * scale
        up, down = slice(rising - 20 * scale, rising + 20 * scale), slice(falling - 12 * scale, falling + 12 * scale)
        for name, around, sign in (("rising", up, 1), ("falling", down, -1)):
            steps = np.diff(seen[around])
            reference_steps = np.diff(slope * blurred[around])
            assert (sign * steps).min() > -1.5, (
                f"a profile across the {name} edge turns back by {-(sign * steps).min():.2f} levels"
            )
            assert np.abs(steps).max() < np.abs(reference_steps).max() + 2.0, (
                f"a step of {np.abs(steps).max():.2f} levels across the {name} edge where the blur has "
                f"{np.abs(reference_steps).max():.2f}"
            )


def test_a_card_shows_the_picture_through_the_blur(request, start):
    scale = 1
    centre = 1920 // 2
    session = start(scale, [centre - 150])
    before = session.settled()
    session.click(centre, BAR_HEIGHT // 2)
    shot = session.settled()
    session.screenshot("card")
    box = before.changed_box(shot, (0, BAR_HEIGHT + 2, 1920, 1080))
    assert box is not None, "the calendar card opened under the clock"
    left, top, right, _ = box
    if is_software(request):
        strip = profile(shot, scale, left + 40, right - 40, (top + 3 - 0, top + 9))
        assert strip.max() - strip.min() < 2.0, "the software card is opaque"
        return
    with watchdog_named(session):
        span = (left + 40, right - 40)
        seen = profile(shot, scale, *span, (top + 3, top + 9))
        blurred = gaussian(columns(scale, 1920, [centre - 150]), SIGMA)[span[0] : span[1]]
        slope, _, error = fit(seen, blurred)
        print(f"card: slope {slope:.3f}, error {error:.2f}")
        assert 0.05 < slope < 0.6, f"the card is translucent over the blur: the picture comes through by {slope:.2f}"
        assert error < 2.0, f"the card is not the blur of the picture: it differs by {error:.2f} levels"
