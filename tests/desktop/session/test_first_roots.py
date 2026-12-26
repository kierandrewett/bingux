"""One plugin's first root does not hold up another plugin's turns (design/shell.md, "Native plugins").

Every native plugin runs on Gnoblin's one plugin thread, so a slow turn of one is a stall of all. The first root of a kind (the window
menu, an OSD card, a toast) is the most expensive turn a plugin takes: it builds a tree, lays text out for the first time and
rasterises icons. This test starts the window tools, the notifications plugin and the OSD together, shows a toast that repaints about
every 50 ms (its timeout ring), and then opens the window menu for the first time (the dearest first root of the five). It reads the
times of the toast's turns from the compositor's log (`time_ms` of each `shell-turn` record) and checks that no gap between two of
them, less the wall time of every turn of another plugin inside it, is longer than the longest such gap before the menu opened by
more than the compositor's own work between turns: a stall that no turn accounts for (a font decode, a wait in a turn's tail, a
sleep) widens the gap beyond that.

A second test makes the warm-up thread slow (`BINGUX_WARM_UP_DELAY_MS` holds it in the reading of the font files for seconds, as a loaded
machine does) and checks that the plugins' first turns do not wait for it: the plugin thread is never to wait for the warm-up.

The gate on a first turn, under 5 ms of CPU time, is `shell-budget.py` (`bxdesktop.logs.judge_sessions`: a first picture and an entry are
kinds of their own, and the run fails on one that is slow more often than the canaries' stalls explain; `BINGUX_BUDGET_GATE=1` fails any
turn over 5 ms on an idle machine); the numbers of each surface are `first-turns.py`. This test holds on a loaded machine too, because it compares wall times of one run with each other.
"""

from __future__ import annotations

import json
import re
import time

import pytest
from bxdesktop import Session
from bxdesktop.kdl import SessionConfig, native_plugin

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
            plugins=tuple(native_plugin(name, library) for name, library in libraries.items()),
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


def longest_unaccounted_gap_ms(toasts: list[int], others: list[Turn], start: int, end: int) -> tuple[float, float]:
    """The longest gap between two turns of the toast in [start, end] once the wall time of every turn of another plugin that ended
    inside it is taken off: what is left is time in which no turn of any plugin ran. Returns that and the gap it is of."""
    inside = [t for t in toasts if start <= t <= end]
    worst = (0.0, 0.0)
    for earlier, later in zip(inside, inside[1:], strict=False):
        taken = sum(turn.wall_ms for turn in others if earlier < turn.at_ms <= later)
        worst = max(worst, (later - earlier - taken, later - earlier))
    return worst


def test_the_first_window_menu_does_not_stall_the_turns_of_a_toast_beyond_its_own_turns(start):
    session = start()
    time.sleep(3.0)  # the plugins' second turns, the warm-up thread
    session.launch(["foot", "-T", "menu-target", "-a", "menu-target"], title="menu-target")
    time.sleep(1.0)
    toast(session, "Repaints", 6000)
    # The toast's own first root is built and its ring is turning. The gaps of this stretch are what a gap with the menu in it is
    # held to: the longest of a few dozen is a steadier figure than the longest of twenty, which moved by a factor of two from
    # one run to the next on the same code.
    time.sleep(3.0)
    asked = int(time.time() * 1000)
    session.key("Alt_L", "space", settle=0.1)
    time.sleep(1.5)
    session.key("Escape")
    time.sleep(0.5)

    every = turns(session)
    toasts = [t.at_ms for t in every if t.plugin == TOASTS]
    others = [t for t in every if t.plugin != TOASTS]
    tools = [t for t in others if t.plugin == TOOLS and t.at_ms >= asked - 50]
    assert len([t for t in toasts if t < asked]) >= 20, "the toast's ring repaints before the menu opens"
    assert tools, "the window tools took a turn for the menu"
    usual, usual_gap = longest_unaccounted_gap_ms(toasts, others, asked - 2800, asked - 50)
    during, during_gap = longest_unaccounted_gap_ms(toasts, others, asked - 50, asked + 1200)
    print(
        f"toast turns: usual longest gap {usual_gap:.0f} ms, longest gap round the menu {during_gap:.0f} ms of which no turn ran for "
        f"{during:.0f} ms (usual {usual:.0f}); window tools' first turns {[round(t.wall_ms, 1) for t in tools[:3]]} ms wall, "
        f"{[round((t.numbers.get('cpu_us', 0) - t.numbers.get('write_cpu_us', 0)) / 1000, 1) for t in tools[:3]]} ms cpu"
    )
    assert during <= usual + SLACK_MS, (
        f"the toast went {during_gap:.0f} ms between two turns while the menu opened, {during:.0f} ms of it with no turn of any plugin "
        f"running (usual {usual:.0f} ms): something outside the turns held the plugin thread"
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
