"""One audio meter for the whole session (design/shell.md, "The audio meter").

The dock's tiles and the switcher's cards both show which application plays sound, and both need the lists of
`bingux-audio-meter`. A session runs one meter: one plugin owns it and tells the other the lists through an export and two events,
and a plugin that finds no owner runs the meter itself.

The meter here is a small script (`BINGUX_AUDIO_METER`) that records its process id when it starts and then waits, so what is
counted is real processes in the session's PID namespace. The script prints a list naming `alpha` once a file exists, so that a
test can see that a plugin that only reads the lists shows them.

Each test starts its own headless Gnoblin.
"""

from __future__ import annotations

import time

import pytest
from bxdesktop import Session
from bxdesktop.kdl import Block, SessionConfig, native_plugin

pytestmark = pytest.mark.needs_gnoblin

# What a meter prints: nothing until /tmp/play exists, then one list with a stream of the application `alpha`.
METER = """#!/bin/sh
echo $$ >> /tmp/meter-pids
while [ ! -e /tmp/play ]; do sleep 0.2; done
printf '[{"id":1,"properties":{"application.id":"alpha.desktop","application.name":"Alpha"}}]\\n'
exec sleep 600
"""

# The meter is started again three seconds after it ends: a count taken after more than that sees any second start.
RESTART_AND_A_BIT = 4.5

PINNED = '[desktop]\n\n[desktop.dock_apps]\npinned_apps = ["alpha", "beta"]\norder = ["alpha", "beta"]\n'


def entry(name: str) -> str:
    return (
        "[Desktop Entry]\nType=Application\n"
        f"Name={name.capitalize()}\nExec=foot -a {name} -T {name} sleep 600\n"
        f"Icon=utilities-terminal\nStartupWMClass={name}\n"
    )


@pytest.fixture
def start(request, plugin_stack, artifact_root):
    """A function that starts a session with the named plugins in that order; every session it made is stopped afterwards."""
    sessions: list[Session] = []
    binaries = {"dock": "bingux-shell-dock", "switcher": "bingux-shell-switcher"}

    def start(plugins: tuple[str, ...], name: str = "") -> Session:
        blocks: list[Block] = []
        for plugin in plugins:
            binary = plugin_stack.shell_plugin(binaries[plugin])
            if binary is None:
                pytest.skip(f"{binaries[plugin]} is not built: `cargo build --manifest-path shell/Cargo.toml`")
            if plugin == "switcher":
                # Two of each would answer one chord.
                blocks += [Block("window-switcher", switch=False), Block("window-menu", switch=False)]
            blocks.append(native_plugin(plugin, binary))
        config = SessionConfig(renderer=request.config.getoption("--renderer"), plugins=tuple(blocks))
        files: dict[str, bytes | str] = {
            f".local/share/applications/{app}.desktop": entry(app) for app in ("alpha", "beta")
        }
        files[".config/bingux/bingux.toml"] = PINNED
        label = f"sound-{request.node.name}{name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            env={"BINGUX_AUDIO_METER": "/tmp/bin/fake-meter"},
            home_files=files,
        )
        sessions.append(session)
        session.start()
        script = session.root / "tmp" / "bin" / "fake-meter"
        script.parent.mkdir(parents=True, exist_ok=True)
        script.write_text(METER)
        script.chmod(0o755)
        # A plugin that asked for the meter before the script was there starts it again three seconds on, which is no second meter.
        session.wait_until(lambda: running(session, plugins), 30, "the plugins to run")
        return session

    yield start
    for session in sessions:
        session.stop()
        assert not session.leftover, f"processes left in the session's PID namespace: {session.leftover}"


def running(session: Session, plugins: tuple[str, ...]) -> bool:
    rows = {row["name"]: row.get("state") for row in session._gnoblin_json("plugin", "list")}
    return all(rows.get(plugin) == "running" for plugin in plugins)


def started(session: Session) -> list[int]:
    """The process id of each run of the meter, in the order they started."""
    log = session.root / "tmp" / "meter-pids"
    return [int(line) for line in log.read_text().split()] if log.exists() else []


def alive(session: Session) -> list[int]:
    """Which of those meters is still a process of the session."""
    pids = started(session)
    if not pids:
        return []
    script = "for p in " + " ".join(map(str, pids)) + "; do kill -0 $p 2>/dev/null && echo $p; done"
    done = session.run(["sh", "-c", script], check=False, display=False)
    return [int(line) for line in done.stdout.split()]


def wait_for_a_meter(session: Session) -> None:
    session.wait_until(lambda: len(started(session)) >= 1, 30, "a meter to start")
    time.sleep(RESTART_AND_A_BIT)


@pytest.mark.parametrize("plugins", [("dock", "switcher"), ("switcher", "dock")], ids=["dock-first", "switcher-first"])
def test_a_session_with_the_dock_and_the_switcher_runs_one_meter_whichever_loads_first(start, plugins):
    session = start(plugins)
    wait_for_a_meter(session)
    assert len(started(session)) == 1, f"the meter was started {len(started(session))} times: {started(session)}"
    assert len(alive(session)) == 1, f"{len(alive(session))} meters are running: {alive(session)}"
    session.log_report().assert_clean()


@pytest.mark.parametrize("plugin", ["dock", "switcher"])
def test_either_plugin_alone_runs_the_meter(start, plugin):
    session = start((plugin,))
    wait_for_a_meter(session)
    assert len(started(session)) == 1, f"the meter was started {len(started(session))} times: {started(session)}"
    assert len(alive(session)) == 1, f"{len(alive(session))} meters are running: {alive(session)}"
    session.log_report().assert_clean()


def test_turning_off_the_plugin_that_owns_the_meter_hands_it_to_the_other(start):
    session = start(("switcher", "dock"))
    wait_for_a_meter(session)
    first = started(session)
    assert len(first) == 1 and alive(session) == first
    # The switcher turned off: its generation retires, kills its meter and says it let go; the dock takes the meter over.
    off = SessionConfig(
        renderer=session.config.renderer,
        plugins=(
            Block("window-switcher", switch=False),
            Block("window-menu", switch=False),
            Block("switcher", switch=False),
            session.config.plugins[-1],
        ),
    )
    (session.root / "home" / ".config" / "gnoblin" / "config.kdl").write_text(off.render())
    session.gnoblinctl("config", "reload")
    session.wait_until(lambda: len(started(session)) == 2, 30, "the dock to start the meter")
    time.sleep(RESTART_AND_A_BIT)
    assert len(started(session)) == 2, f"the meter was started {len(started(session))} times: {started(session)}"
    assert alive(session) == started(session)[1:], f"only the dock's meter runs: {alive(session)} of {started(session)}"
    session.log_report().assert_clean()


def test_a_plugin_that_only_reads_the_lists_shows_the_sound_the_owner_hears(start):
    """The dock loads after the switcher, so the switcher runs the meter and the dock reads from it: the badge of the tile of the
    app that plays sound appears when the meter prints its list."""
    session = start(("switcher", "dock"))
    wait_for_a_meter(session)
    assert len(started(session)) == 1
    _, _, width, height = session.size
    row = 2 * 72 + 4
    centre = round((width - (row + 16)) / 2 + 8 + 36), height - 8 - 44
    region = (centre[0] - 36, centre[1] - 36, centre[0] + 36, centre[1] + 36)
    session.launch(["foot", "-a", "alpha", "-T", "alpha", "sleep", "600"], title="alpha")
    session.wait_until(lambda: not session.capture().is_blank(region, spread=6), 30, "the dock's first tile")
    quiet = session.settled(region)
    (session.root / "tmp" / "play").write_text("")
    session.wait_until(
        lambda: session.capture().changed_fraction(quiet, region, tolerance=12) > 0.05,
        30,
        "the sound badge on alpha's tile",
    )
    session.screenshot("sound-badge")
    assert len(started(session)) == 1 and len(alive(session)) == 1, "reading the lists started no meter"
    session.log_report().assert_clean()
