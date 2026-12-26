"""The bundled plugins a session switches off come from `gnoblin/bingux.kdl`, the file the installed session includes."""

import re
from pathlib import Path

import pytest

from bxdesktop import Session
from bxdesktop.kdl import SHIPPED, Block, SessionConfig, native_plugin, shipped_plugin, shipped_switches

pytestmark = pytest.mark.fast

DESKTOP = Path(__file__).resolve().parents[1]


def test_the_switches_are_the_bundled_plugins_the_shipped_file_turns_off(tmp_path):
    source = tmp_path / "bingux.kdl"
    source.write_text(
        "// A comment: not-a-plugin false\n"
        "lock-screen false\n"
        "window-frames false // the bingux plugin draws the titlebar\n"
        "safe-areas true\n"
        "idle {\n"
        "    lock-on-request false\n"
        "}\n"
        "overview false\n"
    )
    assert shipped_switches(source) == (
        Block("lock-screen", switch=False),
        Block("window-frames", switch=False),
        Block("overview", switch=False),
    )


def test_the_repository_file_switches_off_what_the_installed_session_replaces():
    names = [block.name for block in shipped_switches()]
    assert {"window-frames", "window-switcher", "window-menu", "alerts", "notification-toasts", "overview"} <= set(
        names
    )
    assert "safe-areas" not in names, "a plugin the file turns on is not an opt-out"
    assert SHIPPED.is_file()


def test_a_config_writes_the_switches_and_a_block_of_the_same_name_replaces_one():
    config = SessionConfig(
        plugins=(Block("window-frames", switch=True),),
        blocks=(native_plugin("overview", Path("/x/liboverview.so")),),
        switched_off=(
            Block("window-frames", switch=False),
            Block("alerts", switch=False),
            Block("overview", switch=False),
        ),
    )
    text = config.render()
    assert text.count("window-frames") == 1 and "window-frames true" in text
    assert text.count("overview {") == 1 and "overview false" not in text
    assert "alerts false" in text


@pytest.mark.parametrize("desktop", ["plugins", "quickshell"])
def test_only_a_desktop_of_plugins_starts_with_the_installed_sessions_switches_off(tmp_path, desktop):
    session = Session(None, tmp_path, desktop=desktop)  # type: ignore[arg-type]
    written = session.config_text()
    off = [block.name for block in shipped_switches()]
    switched = [f"{name} false" in written.splitlines() for name in off]
    assert all(switched) if desktop == "plugins" else not any(switched)


def test_a_config_a_test_rewrites_keeps_the_switches(tmp_path):
    session = Session(None, tmp_path, desktop="plugins")  # type: ignore[arg-type]
    rewritten = session.config_text(SessionConfig(plugins=(Block("switcher", switch=False),)))
    assert "window-frames false" in rewritten and "switcher false" in rewritten


def test_no_test_session_copies_a_switch_the_shipped_file_has():
    """A copy in a test drifts from the installed session: a session built without one runs a bundled plugin the real session turns
    off. A test that wants a bundled plugin on says so with `switch=True` and a comment that says why."""
    names = "|".join(re.escape(block.name) for block in shipped_switches())
    copy = re.compile(rf'Block\("({names})",\s*switch=False\)')
    copies = [
        f"{path.relative_to(DESKTOP)}:{number}: {line.strip()}"
        for path in sorted(DESKTOP.rglob("*.py"))
        if "bxdesktop" not in path.parts and path.name != Path(__file__).name
        for number, line in enumerate(path.read_text().splitlines(), 1)
        if copy.search(line)
    ]
    assert copies == []


def test_a_shipped_plugin_block_keeps_its_settings_and_takes_the_library_given(tmp_path):
    source = tmp_path / "bingux.kdl"
    source.write_text(
        'other {\n    path "/usr/lib/other.so"\n    reach 1\n}\n'
        'bingux-window-frames {\n    path "/usr/lib/frames.so"\n    resize-reach 20 // how far\n    label "a b"\n'
        "    shown true\n    ratio 1.5\n}\n"
    )
    block = shipped_plugin("bingux-window-frames", Path("/built/frames.so"), source)
    assert block == Block(
        "bingux-window-frames",
        (("path", Path("/built/frames.so")), ("resize-reach", 20), ("label", "a b"), ("shown", True), ("ratio", 1.5)),
    )
    with pytest.raises(LookupError):
        shipped_plugin("absent", Path("/built/x.so"), source)


def test_the_repository_file_gives_the_frames_plugin_its_reach():
    block = shipped_plugin("bingux-window-frames", Path("/built/frames.so"))
    assert ("resize-reach", 20) in block.settings


def test_the_repository_file_plays_the_maximise_motion_over_250_ms_on_ease_out_quad():
    block = shipped_plugin("window-state", Path("/unused/window-state.so"))
    assert ("maximize-motion", True) in block.settings
    assert ("maximize-duration", 250) in block.settings
    assert ("maximize-easing", "ease-out-quad") in block.settings


def keyboard_repeat(text: str) -> list[str]:
    """The `repeat` lines inside the `keyboard` block of the `input` block of a rendered file."""
    lines = text.splitlines()
    start = lines.index("input {")
    end = lines.index("}", start)
    inside = lines[start:end]
    assert "    keyboard {" in inside
    return [line.strip() for line in inside if line.strip().startswith("repeat ")]


def test_a_session_turns_the_key_repeat_off_unless_a_test_asks_for_it():
    assert keyboard_repeat(SessionConfig().render()) == ["repeat false"]
    assert "input" not in SessionConfig(key_repeat=True).render()


def test_the_key_repeat_setting_joins_the_input_block_a_test_has():
    config = SessionConfig(blocks=(Block("input", children=(Block("mouse", (("speed", -0.2),)),)),))
    text = config.render()
    assert text.count("input {") == 1 and "speed -0.2" in text
    assert keyboard_repeat(text) == ["repeat false"]


def test_a_keyboard_block_a_test_has_keeps_its_own_repeat_and_gains_one_otherwise():
    own = Block("input", children=(Block("keyboard", (("repeat", True), ("delay", 100))),))
    assert keyboard_repeat(SessionConfig(blocks=(own,)).render()) == ["repeat true"]
    other = Block("input", children=(Block("keyboard", (("delay", 100),)),))
    text = SessionConfig(blocks=(other,)).render()
    assert text.count("keyboard {") == 1 and "delay 100" in text
    assert keyboard_repeat(text) == ["repeat false"]


@pytest.mark.parametrize("desktop", ["plugins", "quickshell"])
def test_a_config_a_test_rewrites_keeps_the_key_repeat_off(tmp_path, desktop):
    session = Session(None, tmp_path, desktop=desktop)  # type: ignore[arg-type]
    assert keyboard_repeat(session.config_text(SessionConfig())) == ["repeat false"]
