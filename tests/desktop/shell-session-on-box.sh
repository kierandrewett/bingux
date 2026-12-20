#!/usr/bin/env bash
# Runs tests/desktop/shell-session.sh in a proxbox box and brings the screenshots and logs back.
#
#   tests/desktop/shell-session-on-box.sh BOX GNOBLIN_PREFIX [--renderer software|gles] [pytest arguments]
#
# BOX is a proxbox box with the tools listed in shell-session.sh; GNOBLIN_PREFIX is a Gnoblin install on the box. The checkout
# is copied to ~/work/bingux-shell-session on the box (tracked files and untracked files git does not ignore), and
# the artefacts come back to build/desktop-test/box-<box>/.
set -euo pipefail

box=${1:?usage: shell-session-on-box.sh BOX GNOBLIN_PREFIX [--renderer R] [pytest arguments]}
prefix=${2:?usage: shell-session-on-box.sh BOX GNOBLIN_PREFIX [--renderer R] [pytest arguments]}
shift 2

repo=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
dir=work/bingux-shell-session
out=$repo/build/desktop-test/box-$box
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

cd "$repo"
git ls-files -co --exclude-standard -z | while IFS= read -r -d '' file; do
    [ -e "$file" ] && printf '%s\0' "$file"
done >"$tmp/list"
tar --null -T "$tmp/list" -czf "$tmp/tree.tgz"

# The user to run as in the box, when it is not the box's default: BINGUX_BOX_USER.
user=()
[ -n "${BINGUX_BOX_USER:-}" ] && user=(--user "$BINGUX_BOX_USER")

proxbox exec "${user[@]}" "$box" bash -c "mkdir -p '$dir'"
proxbox push "${user[@]}" "$box" "$tmp/tree.tgz" "$dir/.tree.tgz" >/dev/null
proxbox exec "${user[@]}" "$box" bash -c "cd '$dir' && tar -xzf .tree.tgz && rm .tree.tgz"

status=0
proxbox exec "${user[@]}" "$box" bash -lc \
    "cd '$dir' && GNOBLIN_PREFIX='$prefix' BINGUX_TEST_ARTIFACTS=\$HOME/$dir/artifacts tests/desktop/shell-session.sh $*" || status=$?

rm -rf "$out"
mkdir -p "$out"
proxbox pull "${user[@]}" -r "$box" "$dir/artifacts" "$out" >/dev/null 2>&1 || echo "no artefacts to pull" >&2
echo "artefacts: $out"
exit "$status"
