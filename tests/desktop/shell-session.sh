#!/usr/bin/env bash
# Tier 3 of the shell host, on this machine: build the native Gnoblin plugins of shell/ (libraries, `lib<crate>.so`) and run the session
# test against a Gnoblin prefix. See docs/desktop-testing.md ("The shell session test").
#
#   GNOBLIN_PREFIX=/opt/gnoblin tests/desktop/shell-session.sh [--renderer software|gles] [pytest arguments]
#
# `BINGUX_SHELL_TESTS` names what pytest runs (default: `session`, every `session/test_*.py`). The markers of pytest.ini leave out the files that
# need another stack (`needs_quickshell`, `needs_lock_build`, `needs_installed_prefix`); a `-m` argument selects them, as docs/desktop-testing.md says.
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
python3 -m pytest ${BINGUX_SHELL_TESTS:-session} --renderer "$renderer" --require-desktop "$@" || status=$?
# The turn budget (design/shell.md, "Native plugins"), judged against the stalls that the stall canary measured on this machine
# (docs/desktop-testing.md, "The turn budget"): the verdict counts on a busy machine too. BINGUX_BUDGET_GATE=1 is the gate of an idle
# machine (any turn over the budget fails). Exit 77 from the budget is a skip: the canary saw a machine too busy for a verdict. A skip is
# neither a pass nor a failure of the code, so this script exits 77 as well when the tests passed and nothing was judged: a caller that
# reads only the exit code (CI, the merge and validation scripts) sees "not passed" and cannot count a run with no verdict as green. A test
# failure keeps its own code, and the SKIPPED line is printed whatever the tests did.
budget=0
python3 "$repo/tests/desktop/shell-budget.py" "$BINGUX_TEST_ARTIFACTS" || budget=$?
if [ "$budget" = 77 ]; then
    echo "shell-session: SKIPPED: the turn budget was not judged (the machine was too busy): not a pass (exit 77)"
    [ "$status" = 0 ] && status=77
elif [ "$budget" != 0 ]; then
    status=$budget
fi
exit "$status"
