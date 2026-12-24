#!/usr/bin/env bash
# Makes a Gnoblin prefix whose `gnoblin` writes its log through a slow reader, to find the code that waits for the log
# (docs/desktop-testing.md, "A slow log").
#
#   tests/desktop/slow-log-prefix.sh SOURCE_PREFIX DEST_PREFIX [BYTES_PER_SECOND]
#
# DEST_PREFIX is a copy of SOURCE_PREFIX (a Gnoblin install) whose `bin/gnoblin` is a wrapper; point `GNOBLIN_PREFIX` at it and run
# a session test as usual. The rate defaults to 40000 bytes a second.
set -euo pipefail

source=${1:?the Gnoblin prefix to copy}
dest=${2:?where to make the slow prefix}
rate=${3:-40000}
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)

rm -rf "$dest"
cp -a "$source" "$dest"
mv "$dest/bin/gnoblin" "$dest/bin/gnoblin.real"
install -m 755 "$here/slow-log/gnoblin-slow" "$dest/bin/gnoblin"
install -m 755 "$here/slow-log/slow-reader.py" "$dest/bin/slow-reader.py"
echo "$rate" >"$dest/bin/rate"
echo "$dest: gnoblin reads its log at $rate bytes a second"
