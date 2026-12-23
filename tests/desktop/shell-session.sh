#!/usr/bin/env bash
# Tier 3 of the shell host, on this machine: build the native Gnoblin plugins of shell/ (libraries, `lib<crate>.so`) and run the session
# test against a Gnoblin prefix. See docs/desktop-testing.md ("The shell session test").
#
#   GNOBLIN_PREFIX=/opt/gnoblin tests/desktop/shell-session.sh [--renderer software|gles] [pytest arguments]
#
# `BINGUX_SHELL_TESTS` names the test files to run (default: the host's `hello`, the wallpaper, the OSD, the notifications, the switcher, the window tools, appearance, teardown, the top bar, shared nodes, search and the Control Centre).
#
# Needs: a Gnoblin install (bin/gnoblin, bin/gnoblinctl and its bundled plugins), Rust, bubblewrap, nsenter, dbus-daemon,
# grim, wtype, foot, a C compiler with wayland-scanner, and python3 with pytest, Pillow and numpy.
# Writes screenshots, logs and the exact commands under $BINGUX_TEST_ARTIFACTS (default build/desktop-test/shell-session).
set -euo pipefail

repo=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
: "${GNOBLIN_PREFIX:?set GNOBLIN_PREFIX to a Gnoblin install (a prefix with bin/gnoblin)}"
renderer=software
if [ "${1:-}" = "--renderer" ]; then
    renderer=${2:?--renderer takes software, gles or vulkan}
    shift 2
fi

profile=${BINGUX_SHELL_PROFILE:-release}
target=${CARGO_TARGET_DIR:-$repo/shell/target}
export BINGUX_SHELL_TARGET=$target
export BINGUX_TEST_ARTIFACTS=${BINGUX_TEST_ARTIFACTS:-$repo/build/desktop-test/shell-session}

profile_flag=()
[ "$profile" = release ] && profile_flag=(--release)
# A plugin is a library that records `NEEDED libgnoblin-core.so.1` (and std): the link uses the prefix's own libraries, and the
# libraries are found at run time (the unit and contract tests load them) through the prefix too.
export GNOBLIN_CORE_LIB_DIR=$GNOBLIN_PREFIX/lib GNOBLIN_STD_LIB_DIR=$GNOBLIN_PREFIX/lib GNOBLIN_SERVICES_LIB_DIR=$GNOBLIN_PREFIX/lib
export LD_LIBRARY_PATH=$GNOBLIN_PREFIX/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}
# Every member of the shell workspace: every plugin and test tool is built, so a plugin added to the workspace is never left out
# (a session test skips when its plugin library is missing).
CARGO_TARGET_DIR=$target cargo build --locked --manifest-path "$repo/shell/Cargo.toml" "${profile_flag[@]}" --workspace

mkdir -p "$BINGUX_TEST_ARTIFACTS"
{
    echo "date: $(date -u +%FT%TZ)"
    echo "repo: $(git -C "$repo" rev-parse HEAD 2>/dev/null || echo unknown)"
    echo "gnoblin: $GNOBLIN_PREFIX ($("$GNOBLIN_PREFIX/bin/gnoblin" --version 2>&1 | head -1))"
    echo "renderer: $renderer"
    echo "kernel: $(uname -sr)"
} >"$BINGUX_TEST_ARTIFACTS/environment.txt"

cd "$repo/tests/desktop"
status=0
python3 -m pytest ${BINGUX_SHELL_TESTS:-session/test_host_hello.py session/test_wallpaper.py session/test_osd.py session/test_notifications.py session/test_switcher.py session/test_dock.py session/test_sound.py session/test_window_tools.py session/test_window_frames.py session/test_appearance.py session/test_teardown.py session/test_top_bar.py session/test_shared_nodes.py session/test_search.py session/test_first_roots.py session/test_tooltip_edges.py session/test_control_centre.py} --renderer "$renderer" --require-desktop "$@" || status=$?
# The turn budget (design/shell.md, "Native plugins"). CPU time inflates on a busy machine, so the verdict counts only when
# BINGUX_BUDGET_GATE=1, which is for an idle one (docs/desktop-testing.md, "The turn budget"); otherwise the counts are a report.
if [ "${BINGUX_BUDGET_GATE:-0}" = 1 ]; then
    python3 "$repo/tests/desktop/shell-budget.py" "$BINGUX_TEST_ARTIFACTS" || status=$?
else
    python3 "$repo/tests/desktop/shell-budget.py" "$BINGUX_TEST_ARTIFACTS" || true
fi
exit "$status"
