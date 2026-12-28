"""The shell's pictures are as sharp on a supersampled output as on one that is not, in a real Gnoblin session.

Gnoblin composes an output at `scale * supersample` and averages the frame down to the mode. Clients are told that scale, so a
Wayland app's text is drawn at it and stays sharp. The shell draws its own pictures too (a tooltip, a bar, a card): when it
sized them from the user's scale alone, the compositor stretched them by the factor first and every edge came out soft.

What is read: the tooltip of a dock tile at scale 2, once with no supersampling and once with a factor of 2. The second
capture is the composed frame, `mode * supersample` pixels, so it is averaged down by the factor the way the display averages it
(an exact box average) before the two are compared. Two numbers of the tooltip's box say how sharp it is: the energy of the
luminance gradient (it falls when edges spread over more pixels) and the pixels an edge takes to go from the wallpaper to the
bubble. The supersampled tooltip must be as sharp as the plain one. The renderer is the session's (`--renderer`).
"""

from __future__ import annotations

import time

import numpy as np
import pytest
from bxdesktop import imaging
from test_tooltip_edges import (  # noqa: F401  (`dock` is the fixture of that module: one session with the dock over a solid wallpaper)
    BOTTOM_GAP,
    DOCK_APPS,
    MODE,
    SURFACE_HEIGHT,
    TILE,
    TILE_GAP,
    dock,
)

pytestmark = pytest.mark.needs_gnoblin

SCALE = 2
MODE_SIZE = (1920, 1080)
LUMA = np.array([0.2126, 0.7152, 0.0722])
# How much of the plain tooltip's gradient energy the supersampled one keeps. An edge stretched by the factor and averaged
# down keeps about half; text drawn at the composed scale keeps all of it, give or take the antialiasing.
KEPT = 0.85


def shown(shot: imaging.Screenshot) -> imaging.Screenshot:
    """The frame the display shows: the captured frame averaged down to the mode, an exact box average rounded half up."""
    width, height = shot.size
    factor = width // MODE_SIZE[0]
    assert (width, height) == (MODE_SIZE[0] * factor, MODE_SIZE[1] * factor), f"the capture is {width}x{height}"
    if factor == 1:
        return shot
    blocks = shot.pixels.reshape(height // factor, factor, width // factor, factor, 3).astype(np.uint32)
    count = factor * factor
    return imaging.Screenshot(shot.path, ((blocks.sum(axis=(1, 3)) + count // 2) // count).astype(np.uint8))


def apply(session, factor: int) -> None:
    output = session._objects("output")[0]["id"]
    session.gnoblinctl(
        "output", "call", str(output), "apply", f"mode={MODE}", f"scale={SCALE}", f"supersample={factor}"
    )
    session.relayout()
    time.sleep(1.5)


def tooltip_of_first_tile(session, factor: int):
    """The first dock tile's tooltip as the display shows it, and its box, at a supersample factor of `factor`."""
    apply(session, factor)
    width, height = session.size[2], session.size[3]
    row = len(DOCK_APPS) * TILE + (len(DOCK_APPS) - 1) * TILE_GAP
    x = round((width - (row + 16)) / 2 + 8 + TILE / 2)
    y = round(height - BOTTOM_GAP - SURFACE_HEIGHT / 2)
    top = height - BOTTOM_GAP - SURFACE_HEIGHT
    # Logical pixels to the pixels of the shown frame.
    region = (
        max(0, x - 200) * SCALE,
        (top - 110) * SCALE,
        min(width, x + 200) * SCALE,
        (top - 2) * SCALE,
    )
    session.move(width // 2, height // 2)
    time.sleep(0.8)
    before = shown(session.capture())
    session.move(x, y)
    deadline = time.monotonic() + 10
    while True:
        shot = shown(session.capture())
        if shot.changed_fraction(before, region) > 0.01:
            break
        assert time.monotonic() < deadline, f"no tooltip appeared at a supersample factor of {factor}"
        time.sleep(0.2)
    # The card fades in: read it once it has stopped changing.
    time.sleep(1.0)
    shot = shown(session.capture())
    box = shot.changed_box(before, region, tolerance=6, min_run=12 * SCALE)
    assert box is not None, f"the tooltip drew nothing at a supersample factor of {factor}"
    session.screenshot(f"tooltip-supersample-{factor}")
    return shot, box


def energy(pixels: np.ndarray) -> float:
    """The energy of the luminance gradient: the sum of the squares of the steps between neighbouring pixels. An edge that goes
    from the wallpaper to the bubble in one pixel has all of its step in one square; spread over two, half of it."""
    luma = pixels.astype(float) @ LUMA
    return float((np.diff(luma, axis=1) ** 2).sum() + (np.diff(luma, axis=0) ** 2).sum())


def edge_width(pixels: np.ndarray, box: imaging.Box) -> int:
    """How many pixels the bubble's left edge takes to go from the wallpaper to the bubble, read along the box's middle row."""
    left, top, _, bottom = box
    row = pixels[(top + bottom) // 2, left - 6 : left + 8].astype(float) @ LUMA
    outside, inside = row[0], row[-1]
    assert abs(inside - outside) > 20, f"the edge has no step to measure: {row}"
    levels = (row - outside) / (inside - outside)
    return int(((levels > 0.1) & (levels < 0.9)).sum())


def test_a_dock_tooltip_is_as_sharp_on_a_supersampled_output_as_on_a_plain_one(dock):  # noqa: F811  (the fixture imported above)
    session = dock
    plain, plain_box = tooltip_of_first_tile(session, 1)
    doubled, doubled_box = tooltip_of_first_tile(session, 2)
    # The same tooltip lands in the same place at both factors: the logical layout does not depend on the factor.
    assert all(abs(a - b) <= 2 for a, b in zip(plain_box, doubled_box, strict=True)), (plain_box, doubled_box)

    left, top, right, bottom = plain_box
    crop = (slice(top - 4, bottom + 4), slice(left - 4, right + 4))
    plain_energy, doubled_energy = energy(plain.pixels[crop]), energy(doubled.pixels[crop])
    assert doubled_energy >= KEPT * plain_energy, (
        f"the supersampled tooltip keeps {doubled_energy / plain_energy:.2f} of the plain one's gradient energy, under {KEPT}: "
        "its edges are spread over more pixels"
    )
    plain_width, doubled_width = edge_width(plain.pixels, plain_box), edge_width(doubled.pixels, plain_box)
    assert doubled_width <= plain_width + 1, (
        f"the bubble's edge takes {doubled_width} px at a supersample factor of 2 and {plain_width} px at 1"
    )
    session.log_report().assert_clean()
