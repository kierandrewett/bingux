"""The pointer's picture is the same size on the screen at output scale 2 as at scale 1, whoever drew it.

Each case measures the pointer the way a person sees it: the output captured with the pointer in it (grim's `-c`) against the same
output captured without it, and the smallest box that holds every pixel that differs. The box is converted to logical pixels with the
capture's own size (a capture is the mode's size, the layout's logical size times the scale), so the figures are what the desktop
shows whatever the scale. The pointer sits at the same logical place at both scales and its picture must be the same size within the
rounding of its edge pixels (a logical 24 px picture of the theme).

The cases are the ones whose picture comes from a different place:

- a shell surface: the window frames' title bar, where the plugin asks the compositor for a cursor by name;
- a Wayland client that asks for a named shape (foot, through `cursor-shape`);
- a Wayland client that draws its own cursor surface (GTK 4);
- an X11 client (GTK 4 on Xwayland), whose pointer picture Xwayland hands over at the client scale: a toolkit that picks the
  picture by the size the desktop publishes in its settings must be told that size times the scale, or the pointer is half as large
  at scale 2.

A supersample is not a case: a capture with the pointer in it draws the pointer at the render scale in a mode-sized picture whenever
the output is supersampled, so a capture cannot size it there.
"""

from __future__ import annotations

import time
from pathlib import Path

import numpy as np
import pytest
from bxdesktop import Session
from bxdesktop.kdl import Block, SessionConfig, native_plugin

pytestmark = [pytest.mark.needs_gnoblin]

CLIENT = Path(__file__).resolve().parents[1] / "clients" / "gtk_window.py"
#: How far the box at scale 2 may be from the box at scale 1, in logical pixels: the picture is rendered at the scaled size, and a
#: row or column at its edge may round either way.
TOLERANCE = 2.5


@pytest.fixture
def binary(plugin_stack):
    program = plugin_stack.shell_plugin("bingux-shell-window-frames")
    if program is None:
        pytest.skip(
            "bingux-shell-window-frames is not built: `cargo build --manifest-path shell/Cargo.toml -p bingux-shell-window-frames`"
        )
    return program


@pytest.fixture
def session(request, plugin_stack, artifact_root, binary):
    config = SessionConfig(
        renderer=request.config.getoption("--renderer"),
        plugins=(native_plugin("bingux-window-frames", binary),),
        blocks=(Block("cursor", (("theme", "Adwaita"), ("size", 24))),),
    )
    name = f"cursor-scale-{request.node.callspec.id}"
    started = Session(
        plugin_stack,
        artifact_root / name,
        name=name,
        gpu=request.config.getoption("--gpu"),
        desktop="plugins",
        config=config,
        services=(),
        env={"BINGUX_REDUCED_MOTION": "1"},
    )
    started.start()
    started.wait_until(
        lambda: (
            next((r for r in started._gnoblin_json("plugin", "list") if r["name"] == "bingux-window-frames"), {}).get(
                "state"
            )
            == "running"
        ),
        30,
        "the window-frames plugin to run",
    )
    yield started
    started.stop()
    assert not started.leftover, f"processes left in the session's PID namespace: {started.leftover}"


def set_scale(session: Session, scale: float) -> None:
    output = session._gnoblin_json("output", "list")["objects"][0]["id"]
    session.gnoblinctl("output", "call", str(output), "apply", f"scale={scale}")
    time.sleep(1.5)
    session.relayout()


def window_of(session: Session, window_id: int) -> dict:
    return next(window for window in session.windows() if window["id"] == window_id)


def pointer_size(session: Session, x: int, y: int) -> tuple[float, float]:
    """The size, in logical pixels, of the pointer's picture with the pointer at the logical point (x, y)."""
    for attempt in range(5):
        # The pointer comes from another place each time, so the compositor has a motion to draw it for.
        session.move(x + 5 * (attempt + 1), y + 5, settle=0.3)
        session.move(x, y, settle=1.5)
        shown = session.capture("shown", cursor=True)
        bare = session.capture("bare")
        differs = np.abs(shown.pixels.astype(np.int16) - bare.pixels.astype(np.int16)).max(axis=2) > 0
        rows, columns = np.flatnonzero(differs.any(axis=1)), np.flatnonzero(differs.any(axis=0))
        # A pointer is more than a few pixels: a smaller change is the surface under it (a hover) and the pointer is not drawn yet.
        if rows.size and rows[-1] - rows[0] > 6 and columns[-1] - columns[0] > 4:
            ratio = shown.pixels.shape[1] / session.size[2]
            return (columns[-1] + 1 - columns[0]) / ratio, (rows[-1] + 1 - rows[0]) / ratio
    raise AssertionError(f"no pointer in the capture at {(x, y)} (layout {session.size})")


def foot(session: Session, over_title_bar: bool):
    client = session.launch(["foot", "-T", "term", "-a", "term", "sleep", "600"], title="term", timeout=60)
    time.sleep(1.5)

    def at() -> tuple[int, int]:
        window = window_of(session, client.window["id"])
        return int(window["x"]) + 100, int(window["y"]) + (-15 if over_title_bar else 100)

    return at


def gtk_client(session: Session, backend: str):
    environment = {"GTK_A11Y": "none", "NO_AT_BRIDGE": "1", "GDK_BACKEND": backend}
    if backend == "x11":
        environment["DISPLAY"] = session.x11_display()
    client = session.launch(["python3", str(CLIENT), "plain"], env=environment, title="plain", timeout=60)
    time.sleep(2.0)

    def at() -> tuple[int, int]:
        window = window_of(session, client.window["id"])
        return int(window["x"]) + 100, int(window["y"]) + 100

    return at


CASES = {
    "shell-surface": lambda session: foot(session, True),
    "wayland-foot": lambda session: foot(session, False),
    "wayland-gtk4": lambda session: gtk_client(session, "wayland"),
    "x11-gtk4": lambda session: gtk_client(session, "x11"),
}


@pytest.mark.parametrize("case", CASES)
def test_the_pointer_is_as_large_at_scale_2_as_at_scale_1(session, case):
    set_scale(session, 1.0)
    at = CASES[case](session)
    one = pointer_size(session, *at())
    set_scale(session, 2.0)
    two = pointer_size(session, *at())
    print(f"CURSOR {case} (logical px): scale 1 {one[0]:.1f}x{one[1]:.1f}, scale 2 {two[0]:.1f}x{two[1]:.1f}")
    assert abs(two[0] - one[0]) <= TOLERANCE and abs(two[1] - one[1]) <= TOLERANCE, (
        f"{case}: the pointer is {one[0]:.1f}x{one[1]:.1f} logical px at scale 1 and {two[0]:.1f}x{two[1]:.1f} at scale 2"
    )
    assert session.log_report().errors == []
