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
* Alt+Space opens the window menu on the focused window, and Escape closes it.

It needs an install made for the purpose. Install into a scratch prefix with a scratch config directory, then name both:

    XDG_CONFIG_HOME=$scratch/config python3 scripts/install-shell.py --user --no-systemd --prefix $scratch/prefix --build-dir B
    BINGUX_INSTALLED_PREFIX=$scratch/prefix BINGUX_INSTALLED_CONFIG=$scratch/config BINGUX_TEST_PREFIX=$scratch/prefix \\
        BINGUX_SHELL_TARGET=$scratch/prefix GNOBLIN_PREFIX=... pytest session/test_installed_session.py

The test skips without `BINGUX_INSTALLED_PREFIX` and `BINGUX_INSTALLED_CONFIG`.
"""

from __future__ import annotations

import os
import time
from pathlib import Path

import pytest
from bxdesktop import Session
from bxdesktop.kdl import SessionConfig

pytestmark = pytest.mark.needs_gnoblin

NOTIFICATIONS = "org.freedesktop.Notifications"
OBJECT = "/org/freedesktop/Notifications"

# The plugins the installed file enables, by the name Gnoblin knows them by.
PLUGINS = ("wallpaper", "bingux-notifications", "top-bar", "dock", "osd", "switcher", "window-tools", "search")
# The bundled plugins the file switches off, each replaced by a Bingux surface.
SWITCHED_OFF = (
    "window-switcher",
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
def session(request, plugin_stack, artifact_root, installed):
    prefix, gnoblin = installed
    if plugin_stack.bingux_prefix is None or plugin_stack.bingux_prefix.resolve() != prefix.resolve():
        pytest.skip("BINGUX_TEST_PREFIX must be the installed prefix, so the sandbox can read the installed libraries")
    # The session's home gets the files the installer wrote, by value: `config.kdl` as it is, and what `conf.d/bingux.kdl` links to.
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
        # The plugins live in the compositor's process and find the programs they start (the preview worker's scripts, the sound
        # meter, Settings) by these variables, or on PATH. The install does not set them for a login: here the session's
        # environment names the installed copies, as a launcher script would.
        env={
            "BINGUX_REDUCED_MOTION": "1",
            "BINGUX_HELPER_DIR": str(prefix / "libexec/bingux/shell"),
            "BINGUX_AUDIO_METER": str(prefix / "bin/bingux-audio-meter"),
            "BINGUX_SETTINGS_BIN": str(prefix / "bin/bingux-settings"),
        },
        # An existing user: the first-login card never shows over what the test looks at.
        home_files={**files, ".config/bingux/bingux.toml": "[desktop]\n"},
    )
    try:
        started.start()
        yield started
    finally:
        started.stop()
        assert not started.leftover, f"processes left in the session's PID namespace: {started.leftover}"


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
