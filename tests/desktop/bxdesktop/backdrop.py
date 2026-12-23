"""A bright solid wallpaper for session tests that look at what is drawn over the desktop.

The compositor's own background is black, so a card that leaves black pixels around itself looks the same as one that leaves
the desktop showing, unless a picture is behind it. A test that checks the edges of a card, a tooltip or a popup starts its
session with the wallpaper plugin (`plugin`), the picture in the home (`HOME_FILES`), and calls `show` once the session runs.
"""

from __future__ import annotations

import io
import time

import numpy as np
import pytest
from PIL import Image

from .kdl import Block, native_plugin
from .session import Session

# Orange: nothing a dark glass card draws is near it, and it is nothing like the compositor's black.
WALLPAPER = (214, 120, 40)
PICTURE = "Pictures/backdrop.png"


def _png() -> bytes:
    out = io.BytesIO()
    Image.new("RGB", (1920, 1080), WALLPAPER).save(out, format="PNG")
    return out.getvalue()


HOME_FILES: dict[str, bytes | str] = {PICTURE: _png()}


def plugin(stack) -> Block:
    """The wallpaper plugin, to be listed before the plugins that draw over it; skips the test when it is not built."""
    library = stack.shell_plugin("bingux-shell-wallpaper")
    if library is None:
        pytest.skip(
            "bingux-shell-wallpaper is not built: `cargo build --manifest-path shell/Cargo.toml` and set BINGUX_SHELL_TARGET"
        )
    return native_plugin("wallpaper", library)


def show(session: Session, timeout: float = 30.0) -> None:
    """Points the wallpaper at the solid picture and waits until the middle of the output shows it."""
    target = session.root / "home" / ".config" / "bingux" / "bingux.toml"
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(f'[desktop]\nwallpaper = "{session.home}/{PICTURE}"\n')

    def shown():
        shot = session.capture()
        width, height = shot.size
        middle = shot.region((width // 2 - 50, height // 2 - 50, width // 2 + 50, height // 2 + 50))
        return shot if np.abs(middle.astype(int) - WALLPAPER).max() <= 3 else None

    session.wait_until(shown, timeout, "the solid wallpaper", interval=0.4)
    time.sleep(0.3)


def black_pixels(shot, box: tuple[int, int, int, int]) -> list[tuple[int, int]]:
    """The pixels of `box` (x0, y0, x1, y1) that are black, as (x, y) of the screenshot. Nothing a shell surface draws over the
    wallpaper is black: the darkest glass is a grey of about 14 levels, and text and icons are lighter or coloured."""
    left, top, right, bottom = box
    region = shot.pixels[top:bottom, left:right]
    ys, xs = np.nonzero(region.max(axis=2) <= 2)
    return [(int(x) + left, int(y) + top) for x, y in zip(xs, ys, strict=True)]
