#!/usr/bin/env bash
# The lock screen's session tests, on this machine: build `bingux-lock` for tests and the scripted PAM module, then run
# `session/test_lock.py` against a Gnoblin prefix. See docs/desktop-testing.md ("The lock screen test").
#
#   GNOBLIN_PREFIX=/opt/gnoblin tests/desktop/lock-session.sh [--renderer software|gles] [pytest arguments]
#
# The program is built with `--features test-pam-dir`, which lets it read the PAM services from a directory named by the
# environment. The program people run is built without that feature.
set -euo pipefail

repo=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
: "${GNOBLIN_PREFIX:?set GNOBLIN_PREFIX to a Gnoblin install (a prefix with bin/gnoblin)}"
renderer=software
if [ "${1:-}" = "--renderer" ]; then
    renderer=${2:?--renderer takes software, gles or vulkan}
    shift 2
fi

target=${CARGO_TARGET_DIR:-$repo/shell/target}
# The sandbox sees the shell's target directory read-only, so the test build goes inside it.
export BINGUX_SHELL_TARGET=$target
export BINGUX_TEST_ARTIFACTS=${BINGUX_TEST_ARTIFACTS:-$repo/build/desktop-test/lock-session}
mkdir -p "$target/lock-test" "$BINGUX_TEST_ARTIFACTS"

# LOCK_SESSION_NO_BUILD=1 reuses the binaries of the previous run, for a second renderer on the same tree: each cargo call waits for
# a build slot on a shared machine.
if [ -z "${LOCK_SESSION_NO_BUILD:-}" ]; then
    CARGO_TARGET_DIR=$target/lock-test cargo build --locked --release --features test-pam-dir --manifest-path "$repo/shell/lock/Cargo.toml"
    # The tool that plugs a second output into a headless Gnoblin (`gnoblinctl` has no verb for it), found by the tests in the
    # shell's target directory like the other session suites find it.
    CARGO_TARGET_DIR=$target cargo build --locked --release --manifest-path "$repo/shell/Cargo.toml" -p bingux-test-output
    # The daemon that answers Gnoblin's lock requests (idle, before sleep, `gnoblinctl lock`), found by the tests in the Cargo target.
    CARGO_TARGET_DIR=$target cargo build --locked --release --manifest-path "$repo/services/statusd/Cargo.toml"
    # The plugin that holds the seat's keyboard layouts for the lock (`top-bar::keyboard`), loaded by the layout tests.
    CARGO_TARGET_DIR=$target cargo build --locked --release --manifest-path "$repo/shell/Cargo.toml" -p bingux-shell-top-bar
fi
# Linked against libpam (`pam_get_item` is its): the program opens libpam privately, so a module that leaves the symbol undefined
# is refused by libpam with PAM_MODULE_UNKNOWN, as every real module links the library.
cc -shared -fPIC -Wall -Wextra -O2 -o "$target/lock-test/pam_bxtest.so" "$repo/tests/desktop/lock/pam_bxtest.c" -l:libpam.so.0
export BINGUX_LOCK_TEST_BIN=$target/lock-test/release/bingux-lock
export BINGUX_LOCK_PAM_MODULE=$target/lock-test/pam_bxtest.so

{
    echo "date: $(date -u +%FT%TZ)"
    echo "repo: $(git -C "$repo" rev-parse HEAD 2>/dev/null || echo unknown)"
    echo "gnoblin: $GNOBLIN_PREFIX ($("$GNOBLIN_PREFIX/bin/gnoblin" --version 2>&1 | head -1))"
    echo "renderer: $renderer"
    echo "kernel: $(uname -sr)"
} >"$BINGUX_TEST_ARTIFACTS/environment.txt"

cd "$repo/tests/desktop"
# LOCK_SESSION_TIMEOUT (seconds) bounds the tests only: the builds above wait for a build slot on a shared machine.
exec ${LOCK_SESSION_TIMEOUT:+timeout "$LOCK_SESSION_TIMEOUT"} python3 -m pytest session/test_lock.py -m needs_lock_build --renderer "$renderer" --require-desktop "$@"
