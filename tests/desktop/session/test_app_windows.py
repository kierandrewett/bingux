"""How the Bingux shell treats the windows of applications that draw their own frame, and their modal dialogs, in a real Gnoblin
session with real GTK 4 and libadwaita clients (`tests/desktop/clients/gtk_window.py`), as Wayland windows and as X11 windows.

**Who gets the frame.** The `window-frames` plugin frames a window only when Gnoblin reports its `decoration` as `server`. A GTK 4
window with its own header bar (every libadwaita window) never asks for a frame: it binds no decoration object, so Gnoblin reports
`client` and the window stays bare. A GTK window with no titlebar widget asks the KDE server-decoration protocol for a server-side
frame and gets the plugin's. On X11 the same two clients say it with `_MOTIF_WM_HINTS`, and Gnoblin (since its change "an X11 window
that asks for no decorations is not framed") reports `client` for the one that asks for none.

**Attached dialogs.** A window that is modal and has a parent is part of its parent's window: it
is centred on the parent's frame, moves with it, has no frame of its own, and the parent is dimmed while it is up. A transient
window that is not modal is an ordinary window and keeps its frame.

The tests read what the compositor holds through the plugin's own `window-frames::status` (its `windows` list: each window's
`decoration`, `kind`, parent, and whether the plugin framed it, attached it or dimmed it), and from screenshots for the dim.
They run on both renderers (`--renderer software` and `gles`). The X11 tests need `Xwayland`, and a Gnoblin that reports `client`
for an X11 window that asks for no decorations.

Differences that remain, each with its reason:

* The dim is a black picture over the parent at 30%, which is a brightness of 0.7. It comes in over 0.5 s and goes out over 0.25 s
  with the compositor's default easing, not an ease-out-quad.
* The parent's header bar is dimmed with the rest of the parent, and is not drawn as focused while the dialog has the keyboard.
"""

from __future__ import annotations

import json
import subprocess
import time
from pathlib import Path

import pytest
from bxdesktop import Session
from bxdesktop.kdl import SessionConfig, native_plugin

pytestmark = [pytest.mark.needs_gnoblin]

CLIENT = Path(__file__).resolve().parents[1] / "clients" / "gtk_window.py"
CONTROL = "/tmp/bx-control"
# `Dim` of the plugin: the parent is drawn at 0.7 of its brightness while a dialog is attached.
DIMMED_TO = 0.7


@pytest.fixture(scope="session")
def gtk_clients() -> None:
    """Skips the tests when the machine has no GTK 4 and libadwaita for Python."""
    probe = "import gi; gi.require_version('Gtk', '4.0'); gi.require_version('Adw', '1'); from gi.repository import Adw, Gtk"
    done = subprocess.run(["python3", "-c", probe], capture_output=True, text=True, check=False)
    if done.returncode != 0:
        pytest.skip(f"no PyGObject with GTK 4 and libadwaita: {done.stderr.strip().splitlines()[-1:]}")


@pytest.fixture
def binary(plugin_stack):
    program = plugin_stack.shell_plugin("bingux-shell-window-frames")
    if program is None:
        pytest.skip(
            "bingux-shell-window-frames is not built: `cargo build --manifest-path shell/Cargo.toml -p bingux-shell-window-frames`"
        )
    return program


@pytest.fixture
def start(request, plugin_stack, artifact_root, binary, gtk_clients):
    """A function that starts a session with the window frames; every session it made is stopped afterwards."""
    sessions: list[Session] = []

    def start(scale: float = 1.0, label: str = "") -> Session:
        config = SessionConfig(
            renderer=request.config.getoption("--renderer"),
            plugins=(native_plugin("bingux-window-frames", binary),),
        )
        name = f"app-windows-{request.node.name}{label}"
        session = Session(
            plugin_stack,
            artifact_root / name,
            name=name,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            env={"BINGUX_REDUCED_MOTION": "1"},
        )
        sessions.append(session)
        session.start()
        session.wait_until(lambda: plugin_state(session) == "running", 30, "the window-frames plugin to run")
        if scale != 1.0:
            output = session._gnoblin_json("output", "list")["objects"][0]["id"]
            session.gnoblinctl("output", "call", str(output), "apply", f"scale={scale}")
            time.sleep(1.0)
            session.relayout()
        session.run(["mkdir", "-p", CONTROL])
        return session

    yield start
    for session in sessions:
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


def plugin_state(session: Session) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == "bingux-window-frames"), {}).get("state")


def status(session: Session) -> dict:
    answer = session.gnoblinctl("--json", "plugin", "call", "window-frames::status").strip()
    value = json.loads(answer)
    if isinstance(value, dict):
        value = next((inner for inner in value.values() if isinstance(inner, str)), answer)
    return json.loads(value) if isinstance(value, str) else value


def row(session: Session, app_id: str) -> dict | None:
    """The plugin's row for the window of `app_id`: what Gnoblin reports of it and what the plugin did."""
    return next((window for window in status(session)["windows"] if window["app_id"] == app_id), None)


def launch(session: Session, mode: str, backend: str, **env: str):
    """Starts the GTK client in `mode` as a `backend` (`wayland` or `x11`) window and waits for the compositor to have it."""
    environment = {
        "GTK_A11Y": "none",
        "NO_AT_BRIDGE": "1",
        "WAYLAND_DEBUG": "1",
        "BX_CLIENT_CONTROL": CONTROL,
        "GDK_BACKEND": backend,
        **env,
    }
    if backend == "x11":
        environment["DISPLAY"] = session.x11_display()
    client = session.launch(["python3", str(CLIENT), mode], env=environment, name=f"{mode}-{backend}", timeout=60)
    session.wait_until(
        lambda: row(session, f"bx.{mode}") or (backend == "x11" and row(session, f"Bx.{mode}")), 30, f"{mode}'s row"
    )
    return client


def app_of(session: Session, mode: str) -> str:
    """The application id the compositor shows for the client `mode`: its id on Wayland, its class on X11 (`Bx.<mode>`)."""
    return next(name for name in (f"bx.{mode}", f"Bx.{mode}", mode) if row(session, name))


def settle(session: Session, app: str, check, what: str, timeout: float = 20.0) -> dict:
    return session.wait_until(lambda: (r := row(session, app)) and check(r) and r, timeout, what)


def trigger(session: Session, name: str) -> None:
    session.run(["touch", f"{CONTROL}/{name}"])


def brightness(session: Session, box: tuple[int, int, int, int]) -> float:
    """The mean of a region's channels, 0 to 255, scaled to a physical region of the output."""
    shot = session.capture()
    return float(sum(shot.mean_colour(box))) / 3.0


# ---- who gets the frame --------------------------------------------------------------------------------------------------------


@pytest.mark.parametrize("backend", ["wayland", "x11"])
def test_a_window_with_its_own_header_bar_stays_bare_and_one_with_none_gets_the_frame(start, backend):
    session = start()
    csd = launch(session, "csd", backend)
    plain = launch(session, "plain", backend)
    csd_app, plain_app = app_of(session, "csd"), app_of(session, "plain")
    own = settle(session, csd_app, lambda r: r["decoration"] == "client", "csd to be reported `client`")
    framed = settle(session, plain_app, lambda r: r["framed"], "the plain window to be framed")
    assert framed["decoration"] == "server", framed
    time.sleep(1.5)
    own = row(session, csd_app)
    assert own["decoration"] == "client" and not own["framed"], (
        f"the window with its own header bar is left bare: {own}"
    )
    assert own["y"] == 0, "a bare window has no room taken above it"
    assert framed["y"] > 0, "a framed window has its frame above it"
    frames = [frame["app_id"] for frame in status(session)["frames"]]
    assert frames == [plain_app], frames
    if backend == "wayland":
        # What GTK 4 says on the wire: a window with its own header bar binds the decoration manager and makes no decoration
        # object; one with none makes it and asks for a server-side frame (mode 2 of `org_kde_kwin_server_decoration`).
        own_trace, plain_trace = csd.log.read_text(errors="replace"), plain.log.read_text(errors="replace")
        assert "org_kde_kwin_server_decoration_manager#" in own_trace
        assert ".create(" not in own_trace.split("server_decoration_manager", 1)[1], "the CSD window asked for nothing"
        assert "request_mode(2)" in plain_trace, "the plain window asked for a server-side frame"
    assert session.log_report().errors == []


# ---- modal dialogs ---------------------------------------------------------------------------------------------------------------


def parent_box(parent: dict) -> tuple[int, int, int, int]:
    """A strip at the left of the parent's content that no centred dialog covers, in the output's logical pixels."""
    return (int(parent["x"]) + 8, int(parent["y"]) + 150, int(parent["x"]) + 80, int(parent["y"]) + 230)


@pytest.mark.parametrize(
    ("backend", "scale"), [("wayland", 1.0), ("wayland", 2.0), ("x11", 1.0)], ids=["wayland", "wayland-scale-2", "x11"]
)
def test_a_modal_dialog_is_centred_on_its_parent_unframed_and_the_parent_is_dimmed(start, backend, scale):
    session = start(scale=scale)
    launch(session, "parent", backend)
    app = app_of(session, "parent")
    parent = settle(session, app, lambda r: r["width"] > 0, "the parent to have a size")
    time.sleep(1.0)
    parent = row(session, app)
    box = parent_box(parent)
    physical = tuple(round(v * scale) for v in box)
    before = brightness(session, physical)
    assert not parent["dimmed"]

    trigger(session, "open")
    dialog = session.wait_until(
        lambda: next((w for w in status(session)["windows"] if w["title"] == "dialog" and w["attached"]), None),
        20,
        "the dialog to be attached",
    )
    assert dialog["parent"] == parent["app_id"], dialog
    assert not dialog["framed"], f"an attached dialog has no frame of its own: {dialog}"
    parent = row(session, app)
    # Centred on the parent, to a pixel.
    assert abs((dialog["x"] + dialog["width"] / 2) - (parent["x"] + parent["width"] / 2)) <= 1, (dialog, parent)
    assert abs((dialog["y"] + dialog["height"] / 2) - (parent["y"] + parent["height"] / 2)) <= 1, (dialog, parent)
    assert parent["dimmed"]
    session.wait_until(
        lambda: brightness(session, physical) < before * (DIMMED_TO + 0.05) or None, 10, "the parent to be dimmed"
    )
    dimmed = brightness(session, physical)
    assert abs(dimmed / before - DIMMED_TO) < 0.05, (
        f"the parent is drawn at {DIMMED_TO} of its brightness: {before} to {dimmed}"
    )
    session.screenshot("attached")

    # It moves with the parent: a Super-drag takes the parent 90 px right and 60 px down, and the dialog stays in its middle.
    start_at = (int(parent["x"]) + 40, int(parent["y"]) + 300)
    session.key_down("Super_L")
    session.drag(start_at, (start_at[0] + 90, start_at[1] + 60))
    session.key_up("Super_L")

    def moved():
        parent_now = row(session, app)
        dialog_now = next(w for w in status(session)["windows"] if w["title"] == "dialog")
        return (
            parent_now["x"] > parent["x"] + 60
            and abs((dialog_now["x"] + dialog_now["width"] / 2) - (parent_now["x"] + parent_now["width"] / 2)) <= 1
            and abs((dialog_now["y"] + dialog_now["height"] / 2) - (parent_now["y"] + parent_now["height"] / 2)) <= 1
            and (parent_now, dialog_now)
        )

    parent_now, dialog_now = session.wait_until(moved, 20, "the dialog to follow its parent")
    assert dialog_now["attached"] and not dialog_now["framed"]

    # It goes: the parent is bright again and nothing is dimmed.
    trigger(session, "close")
    session.wait_until(
        lambda: not any(w["title"] == "dialog" for w in status(session)["windows"]) or None, 20, "the dialog to close"
    )
    session.wait_until(lambda: (not row(session, app)["dimmed"]) or None, 10, "the parent not to be dimmed")
    box_now = parent_box(row(session, app))
    physical_now = tuple(round(v * scale) for v in box_now)
    session.wait_until(
        lambda: abs(brightness(session, physical_now) / before - 1.0) < 0.04 or None,
        10,
        "the parent to be as bright as before",
    )
    assert session.log_report().errors == []


def test_a_transient_window_that_is_not_modal_keeps_its_own_frame(start):
    session = start()
    launch(session, "parent", "wayland", BX_CLIENT_DIALOG="modeless")
    trigger(session, "open")
    dialog = session.wait_until(
        lambda: next((w for w in status(session)["windows"] if w["title"] == "dialog" and w["framed"]), None),
        30,
        "the transient window to be framed",
    )
    assert dialog["kind"] == "dialog" and not dialog["attached"], dialog
    assert not row(session, "bx.parent")["dimmed"], "a window that does not block its parent does not dim it"
    assert session.log_report().errors == []
