"""Bingux Settings opens under Gnoblin, shows a page, and navigates to a subpage and back; the dock shows it running.

The desktop is the plugins desktop: Gnoblin with the `dock` plugin. The page checks are the app's (`tests/desktop/apps`); what is
the session's is that the program starts as a window of the desktop, takes a place, and gets a tile in the dock (the dock plugin's
tile for a running app that is not pinned, `test_dock.py`), where the QML shell's test read its dock through IPC.
"""

import pytest
from bxdesktop import Session
from bxdesktop.imaging import centre, ocr_available
from bxdesktop.kdl import SessionConfig, native_plugin

pytestmark = pytest.mark.needs_gnoblin

# The machine's network, modems, displays and input devices are replaced by fixed data,
# as the snapshot probes in scripts/ do, so the page says the same thing everywhere.
FAKES = {
    "BINGUX_SETTINGS_FAKE_NETWORK": "online",
    "BINGUX_SETTINGS_FAKE_MODEM": "ok",
    "BINGUX_SETTINGS_FAKE_DISPLAYS": "1",
    "BINGUX_SETTINGS_FAKE_BLUETOOTH": "1",
    "BINGUX_SETTINGS_FAKE_INPUT": "1",
}

# The dock with one tile (an app that is not pinned): its row is the tile and 16 px of padding either side, 8 px above the bottom edge.
TILE = 72


@pytest.fixture
def desktop_with_dock(request, plugin_stack, artifact_root):
    dock = plugin_stack.shell_plugin("bingux-shell-dock")
    if dock is None:
        pytest.skip("bingux-shell-dock is not built: `cargo build --manifest-path shell/Cargo.toml`")
    entry = (plugin_stack.repo / "apps" / "settings" / "bingux-settings.desktop").read_text()
    label = f"settings-{request.node.name}"
    session = Session(
        plugin_stack,
        artifact_root / label,
        name=label,
        gpu=request.config.getoption("--gpu"),
        desktop="plugins",
        config=SessionConfig(renderer=request.config.getoption("--renderer"), plugins=(native_plugin("dock", dock),)),
        services=(),
        home_files={
            ".local/share/applications/bingux-settings.desktop": entry,
            ".config/bingux/bingux.toml": "[desktop]\n",
        },
    )
    session.start()
    session.wait_until(
        lambda: (
            next((r for r in session._gnoblin_json("plugin", "list") if r["name"] == "dock"), {}).get("state")
            == "running"
        ),
        30,
        "the dock plugin to run",
    )
    output = session._objects("output")[0]["id"]
    session.gnoblinctl("output", "call", str(output), "apply", "mode=1280x720@60.000", "scale=1")
    session.relayout()
    yield session
    session.stop()
    session.assert_ended()


@pytest.fixture
def settings(desktop_with_dock, plugin_stack, tmp_path_factory):
    session = desktop_with_dock
    # The fakes below are honoured only by a build made with `--features snapshot`.
    binary = plugin_stack.snapshot_binary("bingux-settings", tmp_path_factory.mktemp("settings-build"))
    if binary is None:
        pytest.skip(
            "no bingux-settings built with --features snapshot: `cargo build --features snapshot` in apps/settings"
        )
    if not ocr_available():
        pytest.skip("tesseract is not installed: these checks read the page text")
    session.place("bingux-settings", *WINDOW)
    client = session.launch([str(binary), "network"], env=FAKES, title="Settings", timeout=60)
    session.wait_until(lambda: session.capture().find_text("Connections"), 30, "the Network page")
    return client


# The window is put at the top left, 1000x600: above the dock (which starts at 624), so what is behind the dock's tile is the wallpaper.
WINDOW = (0, 0, 1000, 600)
# The page area to the right of the sidebar.
CONTENT = (290, 0, 1000, 600)


def test_settings_opens_on_the_requested_page_in_a_framed_window(desktop_with_dock, settings):
    desktop = desktop_with_dock
    assert settings.window["app_id"] == "bingux-settings"
    assert (settings.window["x"], settings.window["y"]) == (0, 0)
    picture = desktop.screenshot("network-page")
    assert picture.find_text("Network", (300, 50, 700, 110)), "the page title is not Network"
    assert picture.find_text("Connections")
    assert picture.find_text("Wired connection 1")
    # The dock shows the running app: one tile in the middle of the bottom edge, drawn.
    _, _, width, height = desktop.size
    x, y = width // 2, height - 8 - (TILE + 16) // 2
    assert not picture.is_blank((x - 20, y - 20, x + 20, y + 20), spread=6), "the dock has no tile for Settings"


def test_a_row_opens_a_subpage_and_back_returns_to_the_page(desktop_with_dock, settings):
    desktop = desktop_with_dock
    desktop.settled(CONTENT)
    page = desktop.screenshot("before")
    sidebar = (0, 0, 280, 600)

    row = page.find_text("Connected to Home")
    assert row, "the Wi-Fi row is not on the page"
    # Only the chevron at the end of the row opens the subpage; the rest of the row switches Wi-Fi.
    chevron = (943, centre(row)[1] - 4)
    desktop.hover(*chevron, region=(290, row[1] - 30, 1000, row[3] + 30))  # the row lights up when Settings takes input
    desktop.click(*chevron, settle=2.0)

    sub = desktop.screenshot("subpage")
    assert sub.find_text("Available networks"), "the Wi-Fi subpage did not open"
    assert sub.changed_fraction(page, CONTENT) > 0.03
    assert sub.changed_fraction(page, sidebar) < 0.02, "the sidebar changed while a subpage opened"

    desktop.hover(307, 16, region=(290, 0, 330, 35))
    desktop.click(307, 16, settle=1.0)  # the back arrow in the header
    desktop.settled(CONTENT)
    back = desktop.screenshot("back")
    assert back.find_text("Connections") and not back.find_text("Available networks")
    assert back.changed_fraction(page, (0, 0, 1000, 600)) < 0.03, "Back did not restore the page"
