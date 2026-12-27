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


def row(session: Session, key: str) -> dict | None:
    """The plugin's row for a window: what Gnoblin reports of it and what the plugin did. `key` is the title of an ordinary window
    (the clients title themselves by their mode), else an application id. A client's id is its application id on Wayland but its
    window class on X11, where two clients of one program share it, so a test finds its windows by title."""
    windows = status(session)["windows"]
    return next((w for w in windows if w["title"] == key and w["kind"] == "normal"), None) or next(
        (w for w in windows if w["app_id"] == key), None
    )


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
        # GTK 4 draws an X11 window with GL by default, which the session's software Xwayland shows as black: draw with cairo, so
        # that a test that reads the picture (the dim) sees the window.
        environment["DISPLAY"] = session.x11_display()
        environment["GSK_RENDERER"] = "cairo"
    client = session.launch(["python3", str(CLIENT), mode], env=environment, name=f"{mode}-{backend}", timeout=60)
    found = session.wait_until(lambda: titled(session, mode), 30, f"{mode}'s row")
    if found["xwayland"] is not None:  # a Gnoblin that does not publish `xwayland` has nothing to check it against
        assert bool(found["xwayland"]) == (backend == "x11"), f"the client is an {backend} window: {found}"
    return client


X11_HINTS_PR = "kierandrewett/gnoblin#914 (an X11 window that asks for no decorations is left bare; an X11 dialog publishes its parent and modal kind)"


def skip_without_x11_hints(what: str) -> None:
    """Skips a test of what only a Gnoblin with #914 publishes for an X11 window: what the compositor published says it lacks it."""
    pytest.skip(f"this Gnoblin lacks {X11_HINTS_PR}: {what}")


def titled(session: Session, title: str) -> dict | None:
    return next((w for w in status(session)["windows"] if w["title"] == title and w["kind"] == "normal"), None)


def app_of(session: Session, mode: str) -> str:
    """What a test calls the window of the client `mode`: its title, which `row` finds on either backend."""
    return mode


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
    session.wait_until(lambda: row(session, csd_app) and row(session, plain_app), 30, "both windows' rows")
    time.sleep(2.0)
    if backend == "x11" and row(session, csd_app)["decoration"] == "server":
        skip_without_x11_hints(
            "an X11 window whose Motif hints ask for no decorations is published as `server` and framed"
        )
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
    frames = [frame["window"] for frame in status(session)["frames"]]
    assert frames == [framed["window"]], frames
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
    session.wait_until(
        lambda: next((w for w in status(session)["windows"] if w["title"] == "dialog"), None), 20, "the dialog's row"
    )
    time.sleep(1.0)
    seen = next(w for w in status(session)["windows"] if w["title"] == "dialog")
    if backend == "x11" and (seen["kind"] != "modal" or not seen["parent"]):
        skip_without_x11_hints(
            f"a modal X11 dialog is published as kind `{seen['kind']}` with parent `{seen['parent']}`"
        )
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


@pytest.mark.parametrize("backend", ["wayland", "x11"])
def test_dragging_a_modal_dialog_takes_its_parent_with_it_and_the_dim_follows(start, backend):
    session = start()
    launch(session, "parent", backend)
    app = app_of(session, "parent")
    settle(session, app, lambda r: r["width"] > 0, "the parent to have a size")
    time.sleep(1.0)
    before = brightness(session, parent_box(row(session, app)))
    trigger(session, "open")
    seen = session.wait_until(
        lambda: next((w for w in status(session)["windows"] if w["title"] == "dialog"), None), 20, "the dialog's row"
    )
    time.sleep(1.0)
    if backend == "x11" and (seen["kind"] != "modal" or not seen["parent"]):
        skip_without_x11_hints(
            f"a modal X11 dialog is published as kind `{seen['kind']}` with parent `{seen['parent']}`"
        )
    dialog = session.wait_until(
        lambda: next((w for w in status(session)["windows"] if w["title"] == "dialog" and w["attached"]), None),
        20,
        "the dialog to be attached",
    )
    parent = row(session, app)
    session.wait_until(lambda: row(session, app)["dimmed"] or None, 10, "the parent to be dimmed")

    # The user takes hold of the dialog: a Super-drag from its middle moves the dialog 70 px right and 40 px down, and Gnoblin moves
    # the parent by the same distance, so the pair stays as it was and the dim stays over the parent.
    grip = (int(dialog["x"] + dialog["width"] / 2), int(dialog["y"] + dialog["height"] / 2))
    session.key_down("Super_L")
    session.drag(grip, (grip[0] + 70, grip[1] + 40))
    session.key_up("Super_L")

    def moved():
        parent_now = row(session, app)
        dialog_now = next(w for w in status(session)["windows"] if w["title"] == "dialog")
        return (
            abs(parent_now["x"] - (parent["x"] + 70)) <= 1
            and abs(parent_now["y"] - (parent["y"] + 40)) <= 1
            and abs(dialog_now["x"] - (dialog["x"] + 70)) <= 1
            and abs(dialog_now["y"] - (dialog["y"] + 40)) <= 1
            and (parent_now, dialog_now)
        )

    parent_now, dialog_now = session.wait_until(moved, 20, "the parent to follow the dialog")
    assert dialog_now["attached"] and not dialog_now["framed"], dialog_now
    assert parent_now["dimmed"], parent_now
    # The dim is a child of the parent: it is over the parent where the parent is now.
    box_now = parent_box(parent_now)
    session.wait_until(
        lambda: abs(brightness(session, box_now) / before - DIMMED_TO) < 0.05 or None,
        10,
        "the parent to be dimmed where it is now",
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
    assert not row(session, "parent")["dimmed"], "a window that does not block its parent does not dim it"
    assert session.log_report().errors == []


# ---- the real Nautilus ------------------------------------------------------------------------------------------------------------


def nautilus_rows(session: Session) -> list[dict]:
    return [w for w in status(session)["windows"] if "autilus" in (w["app_id"] or "")]


@pytest.mark.parametrize(
    ("backend", "scale"),
    [("wayland", 1.0), ("x11", 1.0), ("wayland", 2.0)],
    ids=["wayland", "x11", "wayland-scale-2"],
)
def test_nautilus_has_no_frame_and_its_properties_window_is_attached_to_it(start, backend, scale):
    """The owner's case: a file manager with its own header bar, and the Properties window that a right click on a folder opens."""
    if subprocess.run(["which", "nautilus"], capture_output=True).returncode != 0:
        pytest.skip("Nautilus is not installed")
    session = start(scale=scale)
    folder = f"{session.home}/Documents-for-properties"
    session.run(["mkdir", "-p", folder])
    environment = {"GTK_A11Y": "none", "NO_AT_BRIDGE": "1", "GDK_BACKEND": backend}
    if backend == "x11":
        environment["DISPLAY"] = session.x11_display()
        environment["GSK_RENDERER"] = "cairo"
    client = session.launch(
        ["nautilus", "--new-window", session.home], env=environment, name=f"nautilus-{backend}", timeout=90
    )
    main = session.wait_until(
        lambda: next((w for w in nautilus_rows(session) if w["kind"] == "normal" and w["width"] > 300), None),
        60,
        "the Nautilus window to have a size",
    )
    # Nautilus is loading its folder until its title says which; a click before then lands on an empty view.
    session.wait_until(
        lambda: next((w for w in nautilus_rows(session) if w["title"] != "Loading…"), None), 60, "Nautilus to load"
    )
    time.sleep(3.0)
    main = next(w for w in nautilus_rows(session) if w["kind"] == "normal")
    if backend == "x11" and main["decoration"] == "server":
        skip_without_x11_hints(
            "an X11 Nautilus, whose Motif hints ask for no decorations, is published as `server` and framed"
        )
    assert main["decoration"] == "client" and not main["framed"], (
        f"Nautilus draws its own header bar and gets no frame: {main}"
    )
    assert bool(main["xwayland"]) == (backend == "x11"), f"Nautilus is an {backend} window: {main}"
    assert [f for f in status(session)["frames"] if "autilus" in f["app_id"]] == []
    session.screenshot("nautilus-open")

    # A right click on a folder, then Properties, the last entry of its menu. The folder is in the grid somewhere right of the
    # sidebar, so each candidate place is tried until the dialog appears.
    dialog = None
    for dx, dy in [(330, 150), (400, 150), (330, 210), (470, 150), (260, 150), (330, 120), (400, 210), (540, 150)] * 2:
        main = next(w for w in nautilus_rows(session) if w["kind"] == "normal")
        session.click(
            int(main["x"]) + min(dx, int(main["width"]) - 20), int(main["y"]) + dy, button="right", settle=0.8
        )
        session.key("Up", settle=0.4)
        session.key("Return", settle=1.5)
        dialog = next((w for w in nautilus_rows(session) if w["kind"] == "modal"), None)
        if dialog:
            break
        session.key("Escape", settle=0.4)
    if not dialog and backend == "x11":
        extra = [w for w in nautilus_rows(session) if w["window"] != main["window"]]
        if extra and not extra[0]["parent"]:
            skip_without_x11_hints(f"the X11 Properties window is published with no parent: {extra[0]}")
    assert dialog, f"no Properties window after a right click and Properties: {nautilus_rows(session)}"
    session.screenshot("nautilus-properties")
    assert dialog["parent"] == main["app_id"], dialog
    session.wait_until(
        lambda: next((w for w in nautilus_rows(session) if w["kind"] == "modal" and w["attached"]), None),
        20,
        "attached",
    )
    dialog = next(w for w in nautilus_rows(session) if w["kind"] == "modal")
    main = next(w for w in nautilus_rows(session) if w["kind"] == "normal")
    assert not dialog["framed"], f"an attached dialog has no frame of its own: {dialog}"
    assert main["dimmed"], f"the parent is dimmed while the dialog is up: {main}"
    # Centred on the parent, unless that would put it off the output: then it is kept on screen.
    want_x = max(main["x"] + (main["width"] - dialog["width"]) / 2, 0)
    want_y = max(main["y"] + (main["height"] - dialog["height"]) / 2, 0)
    assert abs(dialog["x"] - want_x) <= 1.5 and abs(dialog["y"] - want_y) <= 1.5, (dialog, main)

    # It follows its parent: a Super-drag moves Nautilus 60 px right and 20 px down. On a small output Nautilus is as wide as the
    # screen and its dialog covers all of it, so there is no place to start the drag: the move is tested with the other clients.
    start_at = (int(main["x"]) + 40, min(int(main["y"]) + int(main["height"]) - 20, session.size[3] - 80))
    covered = (
        dialog["x"] <= start_at[0] <= dialog["x"] + dialog["width"]
        and dialog["y"] <= start_at[1] <= dialog["y"] + dialog["height"]
    )
    if not covered:
        session.key_down("Super_L")
        session.drag(start_at, (start_at[0] + 60, start_at[1] + 20))
        session.key_up("Super_L")

        def moved():
            parent = next(w for w in nautilus_rows(session) if w["kind"] == "normal")
            child = next(w for w in nautilus_rows(session) if w["kind"] == "modal")
            return (
                parent["x"] > main["x"] + 30
                and abs(child["x"] - (parent["x"] + (parent["width"] - child["width"]) / 2)) <= 1.5
                and abs(child["y"] - (parent["y"] + (parent["height"] - child["height"]) / 2)) <= 1.5
            )

        session.wait_until(lambda: moved() or None, 20, "the Properties window to follow Nautilus")
    del client
    # Nautilus' own pop-up menus close with a Smithay "surface missing from known popups" line, which is not about frames.
    # A "slow callback" line is the plugin thread waiting on a loaded machine (Nautilus opens a lot at once), not about frames.
    # What Nautilus writes to its own log (GTK criticals of its widgets) is the application's business, not the session's.
    errors = [
        e
        for e in session.log_report().errors
        if "known popups" not in e.line and "slow callback" not in e.line and not e.source.startswith("nautilus-")
    ]
    assert errors == [], errors
