"""The Bingux session from an installed tree, started the way a machine starts it: through the `config.kdl` the installer wrote.

Every other session test builds its own `config.kdl` out of the repository's build output. This one starts Gnoblin on the
`config.kdl` and `conf.d/bingux.kdl` that `scripts/install-shell.py --user` wrote, so the file the installer puts on a machine and
the plugins it installs are what runs. It checks that each plugin the file enables is running from the installed library, that
each bundled plugin the shell replaces is off, that the programs the file autostarts are running, and then drives every surface
with real input and looks at the screen:

* the top bar draws at the top edge, and the wallpaper plugin is running below it;
* a tap of Super opens search, a second tap closes it;
* Alt+Tab with two windows opens the switcher's strip, and letting go of Alt closes it;
* a notification on the bus shows a toast at the top right, and closing it takes the toast away;
* `osd::show` draws the card at the bottom;
* Alt+Space opens the window menu on the focused window, and Escape closes it;
* the programs the plugins start are found from where the plugins are installed: the session sets none of
  `BINGUX_HELPER_DIR`, `BINGUX_AUDIO_METER` or `BINGUX_SETTINGS_BIN`, and the search preview's worker, the switcher's sound
  meter and Settings (from the desktop menu) all run from the installed prefix;
* the volume keys make the bundled `media-keys` plugin run `wpctl`.

It needs an install made for the purpose. Install into a scratch prefix with a scratch config directory, then name both:

    XDG_CONFIG_HOME=$scratch/config python3 scripts/install-shell.py --user --no-systemd --prefix $scratch/prefix --build-dir B
    BINGUX_INSTALLED_PREFIX=$scratch/prefix BINGUX_INSTALLED_CONFIG=$scratch/config BINGUX_TEST_PREFIX=$scratch/prefix \\
        BINGUX_SHELL_TARGET=$scratch/prefix GNOBLIN_PREFIX=... pytest session/test_installed_session.py

The test skips without `BINGUX_INSTALLED_PREFIX` and `BINGUX_INSTALLED_CONFIG`.
"""

from __future__ import annotations

import json
import os
import time
from pathlib import Path

import pytest
from bxdesktop import Session
from bxdesktop.kdl import SessionConfig

# needs_installed_prefix: it runs against a scratch install (see the header); the default run leaves it out.
pytestmark = [pytest.mark.needs_gnoblin, pytest.mark.needs_installed_prefix]

NOTIFICATIONS = "org.freedesktop.Notifications"
OBJECT = "/org/freedesktop/Notifications"

# The plugins the installed file enables, by the name Gnoblin knows them by.
PLUGINS = (
    "wallpaper",
    "bingux-notifications",
    "top-bar",
    "control-centre",
    "dock",
    "osd",
    "switcher",
    "bingux-capture",
    "emoji",
    "window-tools",
    "search",
)
# The bundled plugins the file switches off, each replaced by a Bingux surface.
SWITCHED_OFF = (
    "window-switcher",
    "window-frames",
    "window-menu",
    "alerts",
    "notification-toasts",
    "overview",
    "launcher",
    "lock-screen",
)
# The programs the file starts when the session has no systemd to start them.
PROGRAMS = ("bingux-statusd", "bingux-searchd")


@pytest.fixture
def installed():
    prefix, config = os.environ.get("BINGUX_INSTALLED_PREFIX"), os.environ.get("BINGUX_INSTALLED_CONFIG")
    if not prefix or not config:
        pytest.skip(
            "name an installed tree: BINGUX_INSTALLED_PREFIX and BINGUX_INSTALLED_CONFIG (see this file's header)"
        )
    return Path(prefix), Path(config) / "gnoblin"


@pytest.fixture
def start(request, plugin_stack, artifact_root, installed):
    """A function that starts the installed session, with extra environment if a test needs it; every session is stopped after."""
    prefix, gnoblin = installed
    if plugin_stack.bingux_prefix is None or plugin_stack.bingux_prefix.resolve() != prefix.resolve():
        pytest.skip("BINGUX_TEST_PREFIX must be the installed prefix, so the sandbox can read the installed libraries")
    sessions: list[Session] = []

    def start(env: dict[str, str] | None = None, audio: bool = False) -> Session:
        # The session's home gets the files the installer wrote, by value: `config.kdl` as it is, and what `conf.d/bingux.kdl`
        # links to.
        files = {
            ".config/gnoblin/config.kdl": (gnoblin / "config.kdl").read_text(),
            ".config/gnoblin/conf.d/bingux.kdl": (gnoblin / "conf.d/bingux.kdl").read_text(),
        }
        # A test session has no GPU: the one line the harness adds to the installed file is the renderer, after its include.
        renderer = request.config.getoption("--renderer")
        files[".config/gnoblin/config.kdl"] += f'\ncompositor {{\n    renderer "{renderer}"\n}}\n'
        started = Session(
            plugin_stack,
            artifact_root / f"installed-{request.node.name}",
            name="installed",
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=SessionConfig(renderer=renderer),
            services=(),
            audio=audio,
            # Only what a login gives the compositor: no BINGUX_* variable names a helper, and PATH has no folder of the install
            # (the harness would put `<prefix>/bin` on it and name Settings itself; an empty variable is not set), so the plugins find
            # the programs they start from the `prefix` of their blocks.
            env={
                "BINGUX_REDUCED_MOTION": "1",
                "BINGUX_SETTINGS_BIN": "",
                "BINGUX_HELPER_DIR": "",
                "BINGUX_HELPER_BIN": "",
                "BINGUX_AUDIO_METER": "",
                "BINGUX_LOCK_BIN": "",
                "BINGUX_SHELL_CLIENT": "",
                "BINGUX_IMAGE_CLIPBOARD": "",
                "PATH": f"{plugin_stack.gnoblin_prefix}/bin:/tmp/bin:/usr/local/bin:/usr/bin",
                **(env or {}),
            },
            # An existing user: the first-login card never shows over what the test looks at.
            home_files={**files, ".config/bingux/bingux.toml": "[desktop]\n"},
        )
        sessions.append(started)
        started.start()
        return started

    yield start
    for started in sessions:
        started.stop()
        assert not started.leftover, f"processes left in the session's PID namespace: {started.leftover}"


@pytest.fixture
def session(start):
    return start()


def rows(session: Session) -> dict[str, dict]:
    return {row["name"]: row for row in session._gnoblin_json("plugin", "list")}


def gdbus(session: Session, method: str, *args: str):
    return session.run(
        [
            "gdbus",
            "call",
            "--session",
            "--dest",
            NOTIFICATIONS,
            "--object-path",
            OBJECT,
            "--method",
            f"{NOTIFICATIONS}.{method}",
            *args,
        ],
        check=False,
    )


def notify(session: Session, summary: str) -> int:
    reply = gdbus(
        session, "Notify", "--", "test", "0", "", summary, "A toast that stays", "@as []", "{'urgency': <byte 1>}", "0"
    ).stdout
    return int(reply.strip().strip("(),").split()[-1].rstrip(","))


def region(session: Session, left: float, top: float, right: float, bottom: float) -> tuple[int, int, int, int]:
    _, _, width, height = session.size
    return int(width * left), int(height * top), int(width * right), int(height * bottom)


def test_the_installed_file_enables_every_plugin_and_switches_the_replaced_ones_off(session, installed):
    prefix, _ = installed
    session.wait_until(
        lambda: all(rows(session).get(name, {}).get("state") == "running" for name in PLUGINS),
        60,
        "every plugin to run",
    )
    table = rows(session)
    for name in PLUGINS:
        # Each plugin runs from the library the installer put under the prefix, not from anywhere else.
        assert str(table[name]["path"]).startswith(str(prefix / "lib/bingux/plugins")), table[name]
    for name in SWITCHED_OFF:
        assert table[name]["state"] == "disabled", f"{name}: {table[name]}"
    # The programs that stay programs were started by the file's autostart (no systemd here to start them).
    for program in PROGRAMS:
        session.wait_until(
            lambda program=program: session.run(["pgrep", "-x", program], check=False).returncode == 0,
            30,
            f"{program} to run",
        )
    session.log_report().assert_clean()


def test_each_surface_shows_and_answers_real_input(session, installed):
    session.wait_until(
        lambda: all(rows(session).get(name, {}).get("state") == "running" for name in PLUGINS),
        60,
        "every plugin to run",
    )
    time.sleep(2.0)
    _, _, width, height = session.size
    quiet = session.settled()
    session.screenshot("installed-idle")

    # The top bar: its clock and icons are light marks on the dark strip at the top edge, which nothing else draws.
    bar = quiet.pixels[0:32, :, :].astype(int).sum(axis=2)
    assert (bar > 3 * 150).sum() > 100, "the top bar draws light marks (its clock and icons) in the top 32 px"

    # Search: a tap of Super opens its card above the middle, a second tap closes it.
    session.key("Super_L")
    session.wait_until(
        lambda: session.settled().changed_fraction(quiet, region(session, 0.25, 0.15, 0.75, 0.55)) > 0.005,
        10,
        "search to open",
    )
    session.screenshot("installed-search")
    session.key("Super_L")
    session.wait_until(
        lambda: session.settled().changed_fraction(quiet, region(session, 0.25, 0.15, 0.75, 0.55)) < 0.002,
        10,
        "search to close",
    )

    # A toast: a notification on the bus is drawn at the top right, and closing it takes it away.
    column = (width - 420, 36, width, 170)
    identifier = notify(session, "Ada Lovelace")
    session.wait_until(lambda: session.settled().changed_fraction(quiet, column) > 0.002, 10, "the toast to show")
    session.screenshot("installed-toast")
    gdbus(session, "CloseNotification", "--", str(identifier))
    session.wait_until(lambda: session.settled().changed_fraction(quiet, column) < 0.002, 10, "the toast to go")

    # The OSD: the card the plugin draws on request, at the bottom of the output.
    bottom = region(session, 0.3, 0.6, 0.7, 0.95)
    session.gnoblinctl("plugin", "call", "osd::show", "audio-volume-high", "Volume", "0.4", "1.0")
    session.wait_until(lambda: session.settled().changed_fraction(quiet, bottom) > 0.005, 10, "the OSD card to show")
    session.screenshot("installed-osd")
    session.wait_until(lambda: session.settled().changed_fraction(quiet, bottom) < 0.002, 10, "the OSD card to go")

    # The switcher and the window menu need windows.
    for title in ("one", "two"):
        session.launch(["foot", "-T", title, "-a", title, "-W", "50x14"], title=title)
        session.wait_until(
            lambda title=title: any(w["title"] == title and w.get("focused") for w in session.windows()),
            10,
            f"{title} to take focus",
        )
        time.sleep(0.5)
    with_windows = session.settled()
    session.screenshot("installed-windows")
    centre = region(session, 0.2, 0.3, 0.8, 0.7)
    session.key_down("Alt_L")
    session.key_tap("Tab")
    session.wait_until(
        lambda: session.settled().changed_fraction(with_windows, centre) > 0.01, 10, "the switcher's strip to show"
    )
    session.screenshot("installed-switcher")
    session.key_up("Alt_L", settle=0.3)
    session.wait_until(lambda: session.settled().changed_fraction(with_windows, centre) < 0.05, 10, "the strip to go")

    focused = next(w for w in session.windows() if w.get("focused"))
    before_menu = session.settled()
    # A window opens at the top left, so the menu is not in the middle: look at everything below the bar.
    below_bar = region(session, 0, 0.06, 1, 1)
    session.key("Alt_L", "space")
    session.wait_until(
        lambda: session.settled().changed_fraction(before_menu, below_bar) > 0.0005, 10, "the window menu to open"
    )
    session.screenshot("installed-window-menu")
    session.key("Escape")
    session.wait_until(
        lambda: session.settled().changed_fraction(before_menu, below_bar) < 0.0005, 10, "the window menu to close"
    )
    assert focused["title"] in ("one", "two")
    session.log_report().assert_clean()


def running(session: Session, needle: str) -> str:
    """The command lines in the session's PID namespace that contain `needle`."""
    return session.run(["pgrep", "-af", needle], check=False).stdout


def write_program(path: Path, body: str) -> None:
    """Replaces an installed program of the scratch install with a script, so the test sees that and how it was started."""
    path.write_text(f"#!/bin/sh\n{body}\n")
    path.chmod(0o755)


def test_the_programs_the_plugins_start_are_found_from_the_install_with_no_environment(start, installed):
    prefix, _ = installed
    # A test install holds placeholders (or, for the preview worker, a script that needs Python modules the box lacks); these
    # record that they were started and with what. The sandbox's /tmp is the session root's `tmp`.
    write_program(prefix / "bin/bingux-settings", 'echo "settings $*" > /tmp/settings-called')
    write_program(prefix / "bin/bingux-audio-meter", 'echo "meter $*" > /tmp/meter-called; exec sleep 600')
    helper = prefix / "libexec/bingux/shell/preview-document.py"
    helper.write_text(
        "import sys, time\nopen('/tmp/preview-called', 'w').write(' '.join(sys.argv[1:]))\ntime.sleep(600)\n"
    )
    helper.chmod(0o755)
    session = start()
    session.wait_until(
        lambda: all(rows(session).get(name, {}).get("state") == "running" for name in PLUGINS),
        60,
        "every plugin to run",
    )
    time.sleep(2.0)
    tmp = session.root / "tmp"

    # The search preview's worker starts with the plugin, from the installed helper folder, as `python3 -u SCRIPT serve`.
    session.wait_until((tmp / "preview-called").exists, 20, "the preview worker to start from the installed helpers")

    # Settings, from the desktop menu: right click on the bare desktop, the second row, Return.
    _, _, width, height = session.size
    session.click(int(width * 0.6), int(height * 0.6), button="right")
    time.sleep(0.8)
    session.key("Down")
    session.key("Down")
    session.key("Return")
    session.wait_until((tmp / "settings-called").exists, 10, "Settings to start from the desktop menu")
    assert (tmp / "settings-called").read_text().strip() == "settings"

    # The sound meter: the switcher starts it, from the installed copy, when it has windows to badge.
    for title in ("one", "two"):
        session.launch(["foot", "-T", title, "-a", title, "-W", "50x14"], title=title)
        session.wait_until(
            lambda title=title: any(w["title"] == title and w.get("focused") for w in session.windows()),
            10,
            f"{title} to take focus",
        )
    session.key_down("Alt_L")
    session.key_tap("Tab")
    session.wait_until((tmp / "meter-called").exists, 20, "the sound meter to start from the installed copy")
    session.key_up("Alt_L", settle=0.3)
    session.log_report().assert_clean()


def test_the_volume_keys_reach_the_media_keys_plugin_of_the_installed_session(start, installed):
    """A real press of the volume keys makes the bundled `media-keys` plugin run `wpctl`, which the `osd` plugin follows.

    The session has no PipeWire here, so the test stops at `wpctl`; the card follows a live graph in the next test."""
    session = start()
    session.wait_until(
        lambda: all(rows(session).get(name, {}).get("state") == "running" for name in PLUGINS),
        60,
        "every plugin to run",
    )
    assert rows(session)["media-keys"]["state"] == "running", "the bundled media-keys plugin is on"
    calls = session.root / "tmp" / "wpctl-calls"
    program = session.root / "tmp" / "bin" / "wpctl"
    program.parent.mkdir(parents=True, exist_ok=True)
    write_program(program, 'echo "$@" >> /tmp/wpctl-calls')
    for key, word in (("XF86AudioRaiseVolume", "5%+"), ("XF86AudioLowerVolume", "5%-"), ("XF86AudioMute", "toggle")):
        session.key(key)
        session.wait_until(
            lambda word=word: calls.exists() and word in calls.read_text(), 10, f"{key} to run wpctl with {word}"
        )


def test_a_volume_key_shows_the_osd_card_in_the_installed_session(start, installed):
    """A real press of the volume-down key makes `media-keys` run the real `wpctl` on the default sink of a PipeWire graph that was up
    before the compositor, the sink's level moves, and the `osd` plugin draws its card at the bottom of the output.

    The sink takes a new level only while it runs, so the test plays silence into it, as any playing program does."""
    session = start(audio=True)
    session.wait_until(
        lambda: all(rows(session).get(name, {}).get("state") == "running" for name in PLUGINS),
        60,
        "every plugin to run",
    )
    session.spawn(
        ["sh", "-c", "exec pw-cat -p --rate 48000 --channels 2 --format s16 - --raw < /dev/zero"], name="silence"
    )
    time.sleep(3)
    quiet = session.settled()
    bottom = region(session, 0.3, 0.6, 0.7, 0.95)
    session.key("XF86AudioLowerVolume")
    # The card stays 1.5 s: look at once, not after a settled frame.
    shown = []
    for _ in range(10):
        time.sleep(0.15)
        shown.append(session.screenshot("installed-volume-key-osd").changed_fraction(quiet, bottom))
    level = session.run(["wpctl", "get-volume", "@DEFAULT_AUDIO_SINK@"], check=False).stdout.strip()
    assert max(shown) > 0.005, f"no volume card after the key (the sink reads {level!r}): {shown}"
    session.wait_until(lambda: session.settled().changed_fraction(quiet, bottom) < 0.002, 10, "the volume card to go")


def wait_running(session: Session, names=PLUGINS) -> None:
    session.wait_until(
        lambda: all(rows(session).get(name, {}).get("state") == "running" for name in names),
        60,
        "every plugin to run",
    )


def test_the_control_centre_starts_settings_and_the_lock_screen_from_the_install_with_no_environment(start, installed):
    """The gear and the lock button start `bingux-settings` and `bingux-lock` from `<prefix>/bin`: the session names neither."""
    prefix, _ = installed
    write_program(prefix / "bin/bingux-settings", 'echo "settings $*" > /tmp/settings-called')
    write_program(prefix / "bin/bingux-lock", 'echo "lock $*" > /tmp/lock-called')
    session = start()
    wait_running(session)
    time.sleep(2.0)
    tmp = session.root / "tmp"
    _, _, width, _ = session.size
    # The card sits at the right under the bar: 416 px wide, 12 px in from the edge, 40 px down. The gear and the lock button
    # are on its header (`test_control_centre.py`: SETTINGS, LOCK).
    left, top = width - 12 - 416, 40
    for button, word, marker in ((304, "settings", "settings-called"), (383, "lock", "lock-called")):
        session.gnoblinctl("plugin", "call", "controls::panel", "open")
        time.sleep(1.5)
        session.click(left + button, top + 32)
        session.wait_until((tmp / marker).exists, 10, f"{word} to start from the installed prefix")
        assert (tmp / marker).read_text().split()[0] == word
        time.sleep(1.0)
    session.log_report().assert_clean()


def test_a_region_screenshot_is_taken_by_the_installed_worker_with_no_environment(start, installed):
    """Alt+S, a region and Return save a picture: the worker is `<prefix>/libexec/bingux/bingux-shell-client`, which the session
    does not name (`BINGUX_SHELL_CLIENT` is empty) and PATH does not hold."""
    prefix, _ = installed
    worker = prefix / "libexec/bingux/bingux-shell-client"
    if not worker.is_file() or worker.stat().st_size < 100_000:
        pytest.skip("the scratch install holds a placeholder for bingux-shell-client: install the real one")
    session = start()
    wait_running(session)
    time.sleep(2.0)
    session.launch(["foot", "-T", "shot", "-a", "shot", "-W", "50x14"], title="shot")
    session.wait_until(lambda: any(w["title"] == "shot" and w.get("focused") for w in session.windows()), 10, "foot")
    time.sleep(1.0)
    session.key("Alt_L", "s", settle=0.3)
    session.wait_until(lambda: capture_status(session)["opened"], 20, "the selector to open")
    session.wait_until(lambda: capture_status(session)["toolbar"] is not None, 10, "the toolbar")
    assert capture_status(session)["picture"], capture_status(session)["message"]
    time.sleep(1.0)
    region = {"x": 100, "y": 100, "width": 240, "height": 160}
    session.gnoblinctl(
        "--json", "plugin", "call", "capture::configure", json.dumps({"directory": "/tmp/shots", "region": region})
    )
    time.sleep(0.5)
    session.key("Return", settle=0.5)
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline and capture_status(session)["state"] not in ("saved", "error"):
        time.sleep(0.25)
    state = capture_status(session)
    assert state["state"] == "saved", state
    saved = session.root / "tmp" / "shots" / Path(state["saved"]).name
    from PIL import Image

    assert Image.open(saved).size == (240, 160), saved


def capture_status(session: Session) -> dict:
    answer = session.gnoblinctl("--json", "plugin", "call", "capture::status").strip()

    def find(value):
        if isinstance(value, str):
            try:
                return find(json.loads(value))
            except ValueError:
                return None
        if isinstance(value, dict):
            if "opened" in value:
                return value
            for inner in value.values():
                found = find(inner)
                if found is not None:
                    return found
        return None

    found = find(answer)
    assert found is not None, f"capture::status answered {answer!r}"
    return found


def test_an_emoji_is_typed_by_the_installed_program_with_no_environment(start, installed):
    """A choice in the picker is typed into the focused text field by `<prefix>/libexec/bingux/bingux-shell-client`. The text field is
    the test client of the Cargo target, named by `BINGUX_TEST_CLIENT`."""
    prefix, _ = installed
    worker = prefix / "libexec/bingux/bingux-shell-client"
    test_client = os.environ.get("BINGUX_TEST_CLIENT")
    if not worker.is_file() or worker.stat().st_size < 100_000 or not test_client:
        pytest.skip(
            "needs the real worker in the install and BINGUX_TEST_CLIENT (the Cargo target's bingux-test-client)"
        )
    session = start()
    wait_running(session)
    time.sleep(2.0)
    client = session.launch([test_client, "textfield", "/tmp/typed.txt"], title="test-client")
    session.wait_focused(client)
    time.sleep(1.0)
    typed = session.root / "tmp" / "typed.txt"
    session.gnoblinctl("plugin", "call", "emoji::open")
    time.sleep(1.0)
    session.key("Return", settle=0.3)
    session.wait_until(lambda: typed.read_text() != "", 20, "the text field to receive the emoji")
