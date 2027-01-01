"""A Gnoblin prefix that predates the node pivot makes the plugin stack unavailable, with the reason in its message."""

import os

import pytest

from bxdesktop import Stack, StackUnavailable
from bxdesktop.stack import node_members_missing

pytestmark = pytest.mark.fast


def prefix(root, *catalog):
    """A prefix with a compositor binary and a core library whose class catalog holds the names `catalog` as text."""
    (root / "bin").mkdir(parents=True)
    (root / "bin" / "gnoblin").write_bytes(b"\x7fELF")
    (root / "lib").mkdir()
    core = root / "lib" / "libgnoblin-core.so.1.0.0"
    core.write_bytes(b"\0".join([b"opacity", *(name.encode() for name in catalog), b"corner_radius"]))
    (root / "lib" / "libgnoblin-core.so.1").symlink_to(core.name)
    (root / "lib" / "libgnoblin-core.so").symlink_to("libgnoblin-core.so.1")
    return root


def discover_plugins(root, gnoblin):
    target = root / "target"
    target.mkdir()
    environment = {
        "PATH": os.environ["PATH"],
        "GNOBLIN_PREFIX": str(gnoblin),
        "BINGUX_SHELL_TARGET": str(target),
    }
    return Stack.discover(environment, desktop="plugins")


def test_a_prefix_without_the_node_pivot_makes_the_plugin_stack_unavailable(tmp_path):
    stale = prefix(tmp_path / "stale", "buffer")
    assert node_members_missing(stale) == ["pivot_x", "pivot_y"]
    with pytest.raises(StackUnavailable) as error:
        discover_plugins(tmp_path, stale)
    assert "pivot_x, pivot_y" in str(error.value)
    assert str(stale) in str(error.value)


def test_a_prefix_with_the_node_pivot_is_accepted(tmp_path):
    current = prefix(tmp_path / "current", "pivot_x", "pivot_y")
    assert node_members_missing(current) == []
    try:
        discover_plugins(tmp_path, current)
    except StackUnavailable as error:
        # A machine without the session tools says so, but never that the prefix is old.
        assert "pivot" not in str(error)


def test_a_prefix_without_a_core_library_is_left_to_the_other_checks(tmp_path):
    (tmp_path / "bin").mkdir()
    (tmp_path / "bin" / "gnoblin").write_bytes(b"\x7fELF")
    assert node_members_missing(tmp_path) is None


def test_the_quickshell_desktop_does_not_ask_for_the_pivot(tmp_path):
    stale = prefix(tmp_path / "stale", "buffer")
    environment = {"PATH": os.environ["PATH"], "GNOBLIN_PREFIX": str(stale)}
    with pytest.raises(StackUnavailable) as error:
        Stack.discover(environment, desktop="quickshell")
    assert "pivot" not in str(error.value)
