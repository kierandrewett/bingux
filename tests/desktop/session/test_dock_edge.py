"""The dock's top edge in a real Gnoblin session (design/surfaces/dock.md, "The dock's top edge").

The dock publishes where its top edge is (the export `bingux.dock.edge`, `bingux_shell_host::dock_edge`) and the plugins that keep
clear of it follow it, as the QML's `dockTopFromBottom` bindings did: the OSD stands 16 px over `edge + 8` (`shell.qml:334`), and
the notification centre and the control centre keep to `max(104, edge)` (`shell.qml:541,574`), search too while the dock is shown and
to none while it is hidden (`shell.qml:209`). A session with no dock plugin lays out as the QML with `desktop.dock` off (the OSD and
the cards as for a dock at 96, search with nothing kept clear), which every other session test relies on; `test_no_dock.py` measures
it.

The first test is the export's contract: the number follows the icon size and the dock being turned off and on, and a dock that is
off draws nothing. The second changes the icon size and hides the dock under a session that runs the OSD, search, the notification
centre and the control centre, and measures each where the QML put it.
"""

from __future__ import annotations

import json
import time

import numpy as np
import pytest
from bxdesktop import Session
from bxdesktop.kdl import SessionConfig, native_plugin

pytestmark = pytest.mark.needs_gnoblin

BAR = 32
NOTIFICATIONS = "org.freedesktop.Notifications"
NOTIFICATIONS_OBJECT = "/org/freedesktop/Notifications"
# A short output, so that the room the dock leaves a card is what limits the card: on a tall one the cards fit either way.
MODE = "1280x600"


def desktop_entry(name: str) -> str:
    return (
        "[Desktop Entry]\nType=Application\n"
        f"Name={name.capitalize()}\nExec=foot -a {name} -T {name} sleep 600\n"
        f"Icon=utilities-terminal\nStartupWMClass={name}\n"
    )


def preferences(size: int = 56, dock: bool = True) -> str:
    return (
        f"[desktop]\ndock = {str(dock).lower()}\ndock_size = {size}\n\n"
        '[desktop.dock_apps]\npinned_apps = ["alpha", "beta"]\norder = ["alpha", "beta"]\n'
    )


def library(plugin_stack, name: str):
    binary = plugin_stack.shell_plugin(name)
    if binary is None:
        pytest.skip(f"{name} is not built: `cargo build --manifest-path shell/Cargo.toml` and set BINGUX_SHELL_TARGET")
    return binary


@pytest.fixture
def start(request, plugin_stack, artifact_root):
    """A function that starts a session with the dock and, with `consumers`, the plugins that keep clear of it."""
    sessions: list[Session] = []

    def start(consumers: bool = False, mode: str | None = None) -> Session:
        plugins = [native_plugin("dock", library(plugin_stack, "bingux-shell-dock"))]
        if consumers:
            plugins += [
                native_plugin("osd", library(plugin_stack, "bingux-shell-osd")),
                native_plugin("search", library(plugin_stack, "bingux-shell-search"), bar_height=BAR),
                native_plugin("control-centre", library(plugin_stack, "bingux-shell-control-centre")),
                native_plugin("bingux-notifications", library(plugin_stack, "bingux-shell-notifications")),
            ]
        config = SessionConfig(renderer=request.config.getoption("--renderer"), plugins=tuple(plugins))
        files: dict[str, bytes | str] = {
            f".local/share/applications/{app}.desktop": desktop_entry(app) for app in ("alpha", "beta")
        }
        files[".config/bingux/bingux.toml"] = preferences()
        label = f"dock-edge-{request.node.name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            env={"BINGUX_REDUCED_MOTION": "1"},
            home_files=files,
        )
        sessions.append(session)
        session.start()
        session.wait_until(lambda: plugin_state(session, "dock") == "running", 30, "the dock plugin to run")
        if mode:
            output = session._objects("output")[0]["id"]
            session.gnoblinctl("output", "call", str(output), "apply", f"mode={mode}@60.000", "scale=1")
            time.sleep(1.0)
            session.relayout()
        return session

    yield start
    for session in sessions:
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


def plugin_state(session: Session, name: str) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == name), {}).get("state")


def call(session: Session, name: str, *args: str) -> str:
    return session.gnoblinctl("plugin", "call", name, *args)


def edge(session: Session) -> dict:
    """What the dock's export says now."""
    text = call(session, "bingux.dock.edge")
    return json.loads(text[text.index("{") : text.rindex("}") + 1])


def set_preferences(session: Session, size: int = 56, dock: bool = True) -> None:
    (session.root / "home" / ".config" / "bingux" / "bingux.toml").write_text(preferences(size, dock))


def wait_edge(session: Session, top: float, visible: bool = True) -> dict:
    """Waits for the dock to publish `top` and `visible`: the dock reads its preferences twice a second."""
    seen: list[dict] = []

    def published() -> bool:
        seen.append(edge(session))
        return seen[-1]["top"] == top and seen[-1]["visible"] == visible

    try:
        session.wait_until(published, 30, f"the dock to publish top {top}, visible {visible}", interval=0.4)
    except TimeoutError:
        raise TimeoutError(
            f"the dock published {seen[-1] if seen else None}, not top {top}, visible {visible}"
        ) from None
    return seen[-1]


def changed_box(before: np.ndarray, after: np.ndarray, region: tuple[int, int, int, int], tolerance: int = 6):
    """The bounding box (x0, y0, x1, y1) of what differs inside `region` between two screenshots, or None."""
    x0, y0, x1, y1 = region
    a = before[y0:y1, x0:x1, :3].astype(np.int16)
    b = after[y0:y1, x0:x1, :3].astype(np.int16)
    rows, columns = np.where(np.abs(a - b).max(axis=-1) > tolerance)
    if rows.size == 0:
        return None
    return x0 + int(columns.min()), y0 + int(rows.min()), x0 + int(columns.max()) + 1, y0 + int(rows.max()) + 1


def dock_region(session: Session, top: float) -> tuple[int, int, int, int]:
    _, _, width, height = session.size
    return (width // 2 - 200, height - int(top), width // 2 + 200, height)


# ---- the export ------------------------------------------------------------------------------------------------------------


def test_the_dock_publishes_its_top_edge_as_its_icons_and_its_visibility_change(start):
    """`dockTopFromBottom` is the surface (icon + 32) and the 8 px under it: 96 for the default icon of 56, 120 for 80, 72 for 32. A
    dock that is turned off is hidden and says so, keeps its number and draws nothing; turned on again it is back."""
    session = start()
    first = wait_edge(session, 96)
    assert first["output"], "the edge names the output the dock is on"
    region = dock_region(session, 96)
    session.wait_until(
        lambda: not session.capture().is_blank(region, spread=6), 30, "the dock to be drawn", interval=0.5
    )
    for size, top in ((80, 120), (32, 72), (56, 96)):
        set_preferences(session, size)
        published = wait_edge(session, top)
        assert published["output"] == first["output"]
    set_preferences(session, 56, dock=False)
    hidden = wait_edge(session, 96, visible=False)
    assert hidden["output"] == first["output"]
    time.sleep(0.8)
    assert session.capture().is_blank(region, spread=3), "a dock that is off draws nothing"
    set_preferences(session, 56, dock=True)
    wait_edge(session, 96)
    session.wait_until(
        lambda: not session.capture().is_blank(region, spread=6), 30, "the dock to come back", interval=0.5
    )
    session.log_report().assert_clean()


# ---- the plugins that follow it ----------------------------------------------------------------------------------------------


def osd_bottom(session: Session, blank: np.ndarray) -> int:
    """The foot of the OSD's card (its 1 px outline included), read from the screen above the dock's room."""
    _, _, width, height = session.size
    call(session, "osd::show", "audio-volume-high-symbolic", "Speakers", "0.8", "1.0")
    # Down to the dock's own rows (it is the same in both pictures): a card over a dock of 32 ends 96 up, inside the 100 the old bound left.
    region = (width // 2 - 220, height - 330, width // 2 + 220, height - 40)
    box = None

    def up() -> bool:
        nonlocal box
        box = changed_box(blank, session.capture().pixels, region)
        return box is not None

    session.wait_until(up, 10, "the OSD card", interval=0.15)
    time.sleep(0.4)
    box = changed_box(blank, session.capture().pixels, region)
    assert box is not None
    time.sleep(2.0)  # the card's 1.5 s
    return box[3]


def search_top(session: Session, blank: np.ndarray) -> int:
    _, _, width, height = session.size
    call(session, "search::open")
    region = (width // 2 - 400, BAR + 4, width // 2 + 400, height - 100)
    box = None

    def up() -> bool:
        nonlocal box
        box = changed_box(blank, session.capture().pixels, region)
        return box is not None

    session.wait_until(up, 20, "the search card", interval=0.2)
    time.sleep(0.5)
    box = changed_box(blank, session.capture().pixels, region)
    assert box is not None
    call(session, "search::close")
    time.sleep(0.6)
    return box[1]


def control_centre_foot(session: Session, blank: np.ndarray) -> int:
    """The foot of the control centre's card, which a short output cuts at the room the dock leaves it."""
    _, _, width, height = session.size
    call(session, "controls::panel", "open")
    region = (width - 440, 36, width, height)
    box = None

    def up() -> bool:
        nonlocal box
        box = changed_box(blank, session.capture().pixels, region)
        return box is not None

    session.wait_until(up, 20, "the control centre's card", interval=0.2)
    time.sleep(0.8)
    box = changed_box(blank, session.capture().pixels, region)
    assert box is not None
    call(session, "controls::panel", "close")
    time.sleep(0.6)
    return box[3]


def notify(session: Session, summary: str, app: str) -> None:
    """One notification that the service lets go of at once, so it is in the history and on no toast."""
    session.run(
        ["gdbus", "call", "--session", "--dest", NOTIFICATIONS, "--object-path", NOTIFICATIONS_OBJECT,
         "--method", f"{NOTIFICATIONS}.Notify", "--", app, "0", "", summary, "A line of the body", "@as []",
         "{'urgency': <byte 1>}", "150"]
    )  # fmt: skip


def history_height(session: Session, blank: np.ndarray) -> int:
    """The height of the notification centre's card, whose list stops at the room the dock leaves it."""
    _, _, width, height = session.size
    call(session, "notifications::history", "open")
    session.wait_until(
        lambda: json.loads(call(session, "notifications::history", "status"))["open"], 20, "the history to open"
    )
    region = (width - 440, 0, width, height)
    time.sleep(1.0)
    box = changed_box(blank, session.capture().pixels, region)
    assert box is not None
    call(session, "notifications::history", "close")
    time.sleep(0.6)
    return box[3] - box[1]


def search_formula(height: int, inset: float) -> float:
    """Where search's card stands for a dock that keeps `inset` px (`SearchOverlay.qml`, as `test_search.py` has it)."""
    layer = height - BAR - inset
    return BAR + max(16, min(layer * 0.38 - 34, layer - inset - 16 - 64))


def history_list(height: int, inset: float) -> float:
    """`NotificationHistoryPopup.listHeight` with 40 px of bar and button, as `Hub::history_max_list` has it."""
    return min(0.8 * height - 40, height - inset - 8 - 40 - 40)


def wait_serving(session: Session) -> None:
    session.wait_until(
        lambda: session.run(
            ["gdbus", "call", "--session", "--dest", NOTIFICATIONS, "--object-path", NOTIFICATIONS_OBJECT,
             "--method", f"{NOTIFICATIONS}.GetServerInformation"],
            check=False,
        ).returncode == 0,
        30,
        "the notification service",
    )  # fmt: skip


def test_the_osd_search_and_the_cards_keep_clear_of_the_dock_as_its_edge_moves(start):
    session = start(consumers=True, mode=MODE)
    _, _, width, height = session.size
    assert height == 600, session.size
    for name in ("osd", "search", "control-centre", "bingux-notifications"):
        session.wait_until(lambda name=name: plugin_state(session, name) == "running", 30, f"{name} to run")
    wait_serving(session)
    wait_edge(session, 96)
    region = dock_region(session, 96)
    session.wait_until(
        lambda: not session.capture().is_blank(region, spread=6), 30, "the dock to be drawn", interval=0.5
    )
    # One notification for each of 40 applications: a group of one is a row, so the history's list is tall enough to stop at the dock.
    for index in range(40):
        notify(session, f"Note {index}", f"App{index}")
    time.sleep(1.5)
    # The toasts are up for a moment (every card is measured against a screen with none of them).
    toasts = (width - 440, 0, width, height - 110)
    session.wait_until(lambda: session.capture().is_blank(toasts, spread=3), 60, "the toasts to go", interval=1.0)

    def measure(top: float, visible: bool = True) -> dict:
        """Where each card is with the dock's edge at `top`."""
        blank = session.settled().pixels.copy()
        card = {
            "osd": osd_bottom(session, blank),
            "search": search_top(session, blank),
            "control-centre": control_centre_foot(session, blank),
            "history": history_height(session, blank),
        }
        session.screenshot(f"top-{int(top)}-{'shown' if visible else 'hidden'}")
        return card

    # The default dock: the OSD's foot is 16 over the edge and the dock's padding (96 + 8 + 16 = 120 up), the other cards keep 104.
    base = measure(96)
    assert abs(base["osd"] - (height - 120)) <= 2, base
    assert abs(base["search"] - search_formula(height, 104)) <= 2, base
    assert abs(base["control-centre"] - (height - 104 - 8)) <= 2, base
    # An icon of 80: the dock's surface is 112 high, so its edge is at 120.
    set_preferences(session, 80)
    wait_edge(session, 120)
    time.sleep(1.0)
    big = measure(120)
    assert abs(big["osd"] - (height - 144)) <= 2, (big, base)
    assert abs(big["search"] - search_formula(height, 120)) <= 2, (big, base)
    assert abs(big["control-centre"] - (height - 120 - 8)) <= 2, (big, base)
    shrunk = history_list(height, 120) - history_list(height, 104)
    assert abs((big["history"] - base["history"]) - shrunk) <= 2, (big, base, shrunk)
    # An icon of 32: the edge is at 72, under the 104 the cards keep, so only the OSD, which follows the dock down, moves.
    set_preferences(session, 32)
    wait_edge(session, 72)
    time.sleep(1.0)
    small = measure(72)
    assert abs(small["osd"] - (height - 96)) <= 2, (small, base)
    assert abs(small["search"] - base["search"]) <= 2, (small, base)
    assert abs(small["control-centre"] - base["control-centre"]) <= 2, (small, base)
    assert abs(small["history"] - base["history"]) <= 2, (small, base)
    # The dock turned off keeps its number for the cards, and search, which keeps clear of a dock that is shown, has the room back
    # (`dock.visible ? max(104, edge) : 0`).
    set_preferences(session, 80, dock=False)
    wait_edge(session, 120, visible=False)
    time.sleep(1.0)
    hidden = measure(120, visible=False)
    assert abs(hidden["osd"] - (height - 144)) <= 2, (hidden, big)
    assert abs(hidden["search"] - search_formula(height, 0)) <= 2, (hidden, big)
    assert hidden["search"] > big["search"] + 3, (hidden, big)
    assert abs(hidden["control-centre"] - big["control-centre"]) <= 2, (hidden, big)
    assert abs(hidden["history"] - big["history"]) <= 2, (hidden, big)
    session.log_report().assert_clean()
