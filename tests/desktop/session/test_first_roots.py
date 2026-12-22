"""One plugin's first root does not hold up another plugin's turns (design/shell.md, "Native plugins").

Every native plugin runs on Gnoblin's one plugin thread, so a slow turn of one is a stall of all. The first root of a kind (the window
menu, an OSD card, a toast) is the most expensive turn a plugin takes: it builds a tree, lays text out for the first time and
rasterises icons. This test starts the window tools, the notifications plugin and the OSD together, shows a toast that repaints about
every 50 ms (its timeout ring), and then opens the window menu for the first time (the dearest first root of the five). It reads the
times of the toast's turns from the compositor's log (`time_ms` of each `shell-turn` record) and checks that no gap between two of
them is longer than the usual gap plus the wall time of the window tools' own turns: a stall that no turn of the plugin that caused
it accounts for (a font decode, a wait in a turn's tail, a sleep) widens the gap beyond that.

A second test makes the warm-up thread slow (`BINGUX_WARM_UP_DELAY_MS` holds it in the reading of the font files for seconds, as a loaded
machine does) and checks that the plugins' first turns do not wait for it: the plugin thread is never to wait for the warm-up.

The gate itself, a first turn under 5 ms of CPU time on an idle machine, is `shell-budget.py` with `BINGUX_BUDGET_GATE=1`; the numbers
of each surface are `first-turns.py`. This test holds on a loaded machine too, because it compares wall times of one run with each other.
"""

from __future__ import annotations

import json
import re
import time

import pytest
from bxdesktop import Session
from bxdesktop.kdl import Block, SessionConfig, native_plugin

pytestmark = pytest.mark.needs_gnoblin

NOTIFICATIONS = "org.freedesktop.Notifications"
OBJECT = "/org/freedesktop/Notifications"
TOOLS, TOASTS, OSD = "window-tools", "bingux-notifications", "osd"
EXISTING_USER = {".config/bingux/bingux.toml": "[desktop]\n"}
NUMBER = re.compile(r"(\w+)=(\d+)")
PLUGIN = re.compile(r'plugin="([\w-]+)"')
# What a gap may exceed the toast's usual gap and the window tools' turns by: the compositor's own work between two turns.
SLACK_MS = 15.0


@pytest.fixture
def start(request, plugin_stack, artifact_root):
    libraries = {
        name: plugin_stack.shell_plugin(crate)
        for name, crate in (
            (TOOLS, "bingux-shell-window-tools"),
            (TOASTS, "bingux-shell-notifications"),
            (OSD, "bingux-shell-osd"),
        )
    }
    if any(library is None for library in libraries.values()):
        pytest.skip(
            "the window tools, notifications and OSD plugins are not built: `cargo build --manifest-path shell/Cargo.toml`"
        )
    sessions: list[Session] = []

    def start(env: dict[str, str] | None = None) -> Session:
        config = SessionConfig(
            renderer=request.config.getoption("--renderer"),
            plugins=(
                Block("window-menu", switch=False),
                Block("alerts", switch=False),
                *(native_plugin(name, library) for name, library in libraries.items()),
            ),
            blocks=(Block("notification-toasts", switch=False),),
        )
        label = f"first-roots-{request.node.name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            env={"BINGUX_SHELL_TIMING": "1", "BINGUX_REDUCED_MOTION": "0", **(env or {})},
            home_files=EXISTING_USER,
        )
        sessions.append(session)
        session.start()
        for name in libraries:
            session.wait_until(lambda name=name: state(session, name) == "running", 30, f"{name} to run")
        session.wait_until(lambda: serving(session), 30, "Gnoblin to serve the notification name")
        return session

    yield start
    for session in sessions:
        session.stop()


def state(session: Session, name: str) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == name), {}).get("state")


def gdbus(session: Session, method: str, *args: str):
    return session.run(
        ["gdbus", "call", "--session", "--dest", NOTIFICATIONS, "--object-path", OBJECT, "--method", f"{NOTIFICATIONS}.{method}", *args],
        check=False,
    )  # fmt: skip


def serving(session: Session) -> bool:
    done = gdbus(session, "GetServerInformation")
    return done.returncode == 0 and "gnoblin" in done.stdout.lower()


def toast(session: Session, summary: str, timeout_ms: int) -> None:
    gdbus(
        session,
        "Notify",
        "--",
        "test",
        "0",
        "",
        summary,
        "A toast that repaints its ring",
        "@as []",
        "{'urgency': <byte 1>}",
        str(timeout_ms),
    )


class Turn:
    """One `shell-turn` (or `shell: slow turn`) record of the log: which plugin, when it was logged, and what it measured."""

    def __init__(self, plugin: str, at_ms: int, numbers: dict[str, int]):
        self.plugin = plugin
        self.at_ms = at_ms
        self.numbers = numbers

    @property
    def wall_ms(self) -> float:
        return self.numbers.get("total_us", 0) / 1000


def turns(session: Session) -> list[Turn]:
    text = session.gnoblinctl("log", "--json", "--limit", "1000000", check=False, timeout=120)
    found = []
    for line in text.splitlines():
        if not line.startswith("{"):
            continue
        record = json.loads(line)
        message = record.get("message", "")
        if not (message.startswith("shell-turn") or message.startswith("shell: slow turn")):
            continue
        named = PLUGIN.search(record.get("fields", ""))
        numbers = {key: int(value) for key, value in NUMBER.findall(message)}
        found.append(Turn(named.group(1) if named else "?", int(record["time_ms"]), numbers))
    return found


def longest_gap_ms(times: list[int], start: int, end: int) -> float:
    inside = [t for t in times if start <= t <= end]
    return max((later - earlier for earlier, later in zip(inside, inside[1:], strict=False)), default=0)


def test_the_first_window_menu_does_not_stall_the_turns_of_a_toast_beyond_its_own_turns(start):
    session = start()
    time.sleep(3.0)  # the plugins' second turns, the warm-up thread
    session.launch(["foot", "-T", "menu-target", "-a", "menu-target"], title="menu-target")
    time.sleep(1.0)
    toast(session, "Repaints", 6000)
    time.sleep(1.5)  # the toast's own first root is built and its ring is turning
    asked = int(time.time() * 1000)
    session.key("Alt_L", "space", settle=0.1)
    time.sleep(1.5)
    session.key("Escape")
    time.sleep(0.5)

    every = turns(session)
    toasts = [t.at_ms for t in every if t.plugin == TOASTS]
    tools = [t for t in every if t.plugin == TOOLS and t.at_ms >= asked - 50]
    assert len([t for t in toasts if t < asked]) >= 5, "the toast's ring repaints before the menu opens"
    assert tools, "the window tools took a turn for the menu"
    usual = longest_gap_ms(toasts, asked - 1200, asked - 50)
    during = longest_gap_ms(toasts, asked - 50, asked + 1200)
    own = sum(t.wall_ms for t in tools[:3])
    print(
        f"toast turns: usual longest gap {usual:.0f} ms, longest gap round the menu {during:.0f} ms; "
        f"window tools' first turns {[round(t.wall_ms, 1) for t in tools[:3]]} ms wall, "
        f"{[round((t.numbers.get('cpu_us', 0) - t.numbers.get('write_cpu_us', 0)) / 1000, 1) for t in tools[:3]]} ms cpu"
    )
    assert during <= usual + own + SLACK_MS, (
        f"the toast went {during:.0f} ms between two turns while the menu opened (usual {usual:.0f} ms, the window tools' "
        f"own turns {own:.0f} ms): something outside the window tools' turns held the plugin thread"
    )


def test_a_slow_warm_up_does_not_hold_the_plugin_thread(start):
    """The plugins' first posts and turns run while the warm-up thread is held in the font files for 6 s."""
    session = start({"BINGUX_WARM_UP_DELAY_MS": "6000"})
    took = []
    for _ in range(5):
        began = time.monotonic()
        # Every call is a turn of the plugin thread: the second one is where the host prepares the thread's fonts.
        session.gnoblinctl("plugin", "call", "notifications::history", "close", check=False, timeout=30)
        took.append(time.monotonic() - began)
        time.sleep(0.3)
    print(f"calls took {[round(t, 2) for t in took]} s while the warm-up was held for 6 s")
    log = session.tail("gnoblin.log", 1_000_000)
    assert "ran past its" not in log, "a callback of the plugin thread ran past its budget"
    assert max(took) < 1.5, f"a turn waited: {took}"
