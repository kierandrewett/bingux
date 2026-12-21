#!/usr/bin/env bash
# Tier 3 of the shell host, on this machine: build the Gnoblin plugins of shell/ and run the session test against a Gnoblin
# prefix. See docs/desktop-testing.md ("The shell session test").
#
#   GNOBLIN_PREFIX=/opt/gnoblin tests/desktop/shell-session.sh [--renderer software|gles] [pytest arguments]
#
# `BINGUX_SHELL_TESTS` names the test files to run (default: the host's `hello`, the wallpaper, the OSD, the notifications, the switcher and the window tools).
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
CARGO_TARGET_DIR=$target cargo build --locked --manifest-path "$repo/shell/Cargo.toml" "${profile_flag[@]}" -p bingux-shell-hello -p bingux-shell-wallpaper -p bingux-shell-osd -p bingux-shell-notifications -p bingux-shell-switcher -p bingux-shell-window-tools -p bingux-test-panel-emitter -p bingux-test-output
# The switcher's key plugin is native, so it is a workspace of its own (shell/native/switcher-keys).
CARGO_TARGET_DIR=$target cargo build --locked --manifest-path "$repo/shell/native/switcher-keys/Cargo.toml" "${profile_flag[@]}"

mkdir -p "$BINGUX_TEST_ARTIFACTS"
{
    echo "date: $(date -u +%FT%TZ)"
    echo "repo: $(git -C "$repo" rev-parse HEAD 2>/dev/null || echo unknown)"
    echo "gnoblin: $GNOBLIN_PREFIX ($("$GNOBLIN_PREFIX/bin/gnoblin" --version 2>&1 | head -1))"
    echo "renderer: $renderer"
    echo "kernel: $(uname -sr)"
} >"$BINGUX_TEST_ARTIFACTS/environment.txt"

cd "$repo/tests/desktop"
exec python3 -m pytest ${BINGUX_SHELL_TESTS:-session/test_host_hello.py session/test_wallpaper.py session/test_osd.py session/test_notifications.py session/test_switcher.py session/test_window_tools.py} --renderer "$renderer" --require-desktop "$@"
