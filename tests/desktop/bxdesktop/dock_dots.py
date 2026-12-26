"""The window dots under a dock tile, read from a screenshot's pixels.

A tile's strip of dots (`indicators_at` in `crates/ui/src/desktop/dock.rs`) is 8 px high and hangs from 5 px above the bottom of the
tile's box (a tile is `TILE` px square), so it starts at `centre + TILE / 2 - 5` for a tile centred on `centre`; the dots are 6 px
high, 1 px down in the strip, and the focused window's is a 16 px accent pill where the others are 6 px muted dots.
"""

from __future__ import annotations

import numpy as np

# A tile's box, in logical pixels (design/surfaces/dock.md, "Geometry").
TILE = 72
# The strip's height, and how far above the bottom of the tile's box it starts.
STRIP_HEIGHT, STRIP_OVERLAP = 8, 5
# How far a pixel may differ from the colour at the edges of the box in its row and still be the plate's or the dock's.
DIFFERENT = 40
# How far either side of the tile's middle the strip is read.
REACH = 20


def dot_strip(shot, x: int, centre_y: int, tile: int = TILE) -> tuple[int, list[int]] | None:
    """The strip of window dots under the tile centred at (`x`, `centre_y`): how many columns it covers and the mean colour of its pixels.

    What is not a dot is the tile's plate or the dock's fill, flat across the strip's rows, so a pixel that differs from the colour at
    the edges of the box in the same row is a dot's. None when there are none."""
    top = centre_y + tile // 2 - STRIP_OVERLAP
    region = shot.region((x - REACH, top, x + REACH, top + STRIP_HEIGHT)).astype(np.int16)
    edges = np.concatenate([region[:, :4], region[:, -4:]], axis=1)
    background = np.median(edges, axis=1)
    difference = np.abs(region - background[:, None, :]).max(axis=2) > DIFFERENT
    columns = np.flatnonzero(difference.any(axis=0))
    if columns.size == 0:
        return None
    return int(columns.size), region[difference].mean(axis=0).astype(int).tolist()


def saturation(colour: list[int]) -> float:
    """How far a colour is from grey, 0 to 1: the accent is saturated, the muted dot is not."""
    return (max(colour) - min(colour)) / max(1, max(colour))
