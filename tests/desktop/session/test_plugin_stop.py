"""A plugin that is switched off, or that stops, takes everything it drew with it (design/shell.md, "Native plugins").

Each test starts a Gnoblin session with only a probe plugin (`tests/desktop/plugins/tree-probe`, which lists the compositor's whole
tree), reads the tree, switches the plugin under test on in `config.kdl`, lets it draw (a window frame), then switches it off again
and reloads the configuration. Gnoblin removes what the plugin made; the shell has no teardown of its own. What the tree holds then
must be what it held before the plugin ran: no node, no window frame, and no program the plugin started. Switching it on again
draws what the first time drew, once.

The tree is compared by class and name, not by id: the nodes of the second run are new nodes.
"""

from __future__ import annotations

import json
import re
import time
from collections import Counter
from dataclasses import dataclass
from pathlib import Path

import pytest
from bxdesktop import Session
from bxdesktop.kdl import SessionConfig, native_plugin
from bxdesktop.session import processes_in_namespace

pytestmark = pytest.mark.needs_gnoblin

PROBE = "tree-probe"
# What a frame's bar is filled with in the dark scheme (`Palette::dark().sidebar`), the chrome tone of a bingux-ui header.
CHROME = (0x2E, 0x2E, 0x32)


@dataclass(frozen=True)
class Case:
    """A plugin of the shell, as a session runs it: its crate, its name in `config.kdl`, and what makes it draw."""

    crate: str
    name: str


FRAMES = Case("bingux-shell-window-frames", "bingux-window-frames")


@pytest.fixture
def probe(plugin_stack):
    library = plugin_stack.shell_plugin("bingux-test-tree-probe")
    if library is None:
        pytest.skip("bingux-test-tree-probe is not built: `cargo build --manifest-path shell/Cargo.toml`")
    return library


@pytest.fixture
def library(plugin_stack, request):
    case: Case = request.param if hasattr(request, "param") else FRAMES
    found = plugin_stack.shell_plugin(case.crate)
    if found is None:
        pytest.skip(f"{case.crate} is not built: `cargo build --manifest-path shell/Cargo.toml`")
    return found


class Run:
    """A session with the probe, and the plugin under test that a test switches on and off."""

    def __init__(self, session: Session, config, probe: Path, case: Case, library: Path):
        self.session, self.config, self.probe, self.case, self.library = session, config, probe, case, library

    def write(self, enabled: bool) -> None:
        plugin = native_plugin(self.case.name, self.library, **({} if enabled else {"enabled": False}))
        config = SessionConfig(
            renderer=self.config.renderer, plugins=(native_plugin(PROBE, self.probe), plugin), blocks=self.config.blocks
        )
        path = self.session.root / "home" / ".config" / "gnoblin" / "config.kdl"
        path.write_text(self.session.config_text(config))
        self.session.gnoblinctl("config", "reload")

    def state(self) -> str | None:
        rows = self.session._gnoblin_json("plugin", "list")
        return next((row for row in rows if row["name"] == self.case.name), {}).get("state")

    def switch(self, enabled: bool) -> None:
        self.write(enabled)
        want = "running" if enabled else "disabled"
        self.session.wait_until(lambda: self.state() == want, 30, f"{self.case.name} to be {want}")

    def nodes(self) -> list[dict]:
        answer = self.session.gnoblinctl("--json", "plugin", "call", "tree-probe::nodes").strip()
        value = json.loads(answer)
        if isinstance(value, dict):
            value = next((inner for inner in value.values() if isinstance(inner, str)), answer)
        return json.loads(value) if isinstance(value, str) else value

    def programs(self) -> Counter:
        """What runs in the session's PID namespace, by program name."""
        names: Counter = Counter()
        for pid in processes_in_namespace(self.session.namespaces["pid"]):
            try:
                names[Path(f"/proc/{pid}/comm").read_text().strip()] += 1
            except OSError:  # gone since the list was made
                pass
        return names


def is_bar(row: dict) -> bool:
    """A window frame's bar: the host names a mounted node `<library>: titlebar#<n>`."""
    return re.search(r"titlebar#\d+$", row["name"]) is not None


def shape(rows: list[dict]) -> Counter:
    """The tree as classes and names, with the numbers of a name (an output, an incarnation) taken out. The windows and their
    surfaces are the clients', so they are not counted: the test opens windows after it reads the tree the first time."""
    return Counter(
        (row["class"], re.sub(r"\d+", "N", row["name"])) for row in rows if row["class"] not in ("window", "surface")
    )


def extra(after: Counter, before: Counter) -> dict:
    return {key: count for key, count in (after - before).items()}


@pytest.fixture
def start(request, plugin_stack, artifact_root, probe):
    sessions: list[Session] = []

    def start(case: Case, library: Path, env: dict[str, str] | None = None) -> Run:
        config = SessionConfig(renderer=request.config.getoption("--renderer"))
        name = f"plugin-stop-{request.node.name}"
        session = Session(
            plugin_stack,
            artifact_root / name,
            name=name,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=SessionConfig(renderer=config.renderer, plugins=(native_plugin(PROBE, probe),)),
            services=(),
            env={"BINGUX_COLOR_SCHEME": "prefer-dark", "BINGUX_REDUCED_MOTION": "1", **(env or {})},
        )
        sessions.append(session)
        session.start()
        run = Run(session, config, probe, case, library)
        session.wait_until(lambda: run.nodes() or None, 30, "the probe to answer")
        return run

    yield start
    for session in sessions:
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


def open_terminal(session: Session, name: str):
    client = session.launch(
        ["foot", "-T", name, "-a", name, "-W", "50x14", "-o", "resize-by-cells=no", "sleep", "600"], title=name
    )
    session.wait_until(
        lambda: next((w for w in session.windows() if w["id"] == client.window["id"] and w.get("focused")), None),
        10,
        f"{name} to take focus",
    )
    return client


def bar_at(session: Session, window: dict) -> tuple[int, int, int]:
    """The colour of the screen just above a window's content: the bar of its frame, or whatever is behind it."""
    shot = session.capture()
    x, y = int(window["x"] + 60), int(window["y"] - 16)
    r, g, b = shot.pixels[y, x][:3]
    return int(r), int(g), int(b)


def test_switching_the_window_frames_off_takes_every_frame_away_and_on_again_draws_each_once(start, library):
    run = start(FRAMES, library)
    session = run.session
    before = run.nodes()
    run.switch(True)
    first = open_terminal(session, "first")
    second = open_terminal(session, "second")
    # What the test started (the terminals and their `sleep`) is not what the plugin left behind.
    programs = run.programs()
    session.wait_until(
        lambda: [row for row in run.nodes() if is_bar(row)] and True,
        30,
        "a bar on each window",
    )
    framed = run.nodes()
    bars = [row for row in framed if is_bar(row)]
    handles = [row for row in framed if row["name"].endswith("resize-handle")]
    assert len(bars) == 2 and len(handles) == 16, (
        f"two windows, a bar and eight handles each: {len(bars)} {len(handles)}"
    )
    time.sleep(0.5)
    window = next(w for w in session.windows() if w["id"] == first.window["id"])
    assert bar_at(session, window) == CHROME, "the window has its bar"
    drawn = shape(framed)

    run.switch(False)
    session.wait_until(
        lambda: not extra(shape(run.nodes()), shape(before)) or None,
        10,
        "the tree to be what it was before the plugin",
    )
    left = extra(shape(run.nodes()), shape(before))
    assert left == {}, f"the plugin left nodes behind: {left}"
    time.sleep(0.5)
    window = next(w for w in session.windows() if w["id"] == first.window["id"])
    assert bar_at(session, window) != CHROME, "no bar is drawn over a window once the plugin is off"
    assert not extra(run.programs(), programs), f"programs left: {extra(run.programs(), programs)}"
    session.screenshot("frames-off")

    run.switch(True)
    session.wait_until(lambda: len([r for r in run.nodes() if is_bar(r)]) == 2 or None, 30, "bars")
    time.sleep(0.5)
    again = shape(run.nodes())
    assert extra(again, drawn) == {} and extra(drawn, again) == {}, (
        f"switching it on again draws what the first time drew: more {extra(again, drawn)}, fewer {extra(drawn, again)}"
    )
    del first, second
