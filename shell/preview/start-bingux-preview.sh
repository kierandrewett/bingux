#!/usr/bin/env bash
# Starts the Bingux shell preview: a nested Gnoblin session (gnoblin-devkit, in a window on this desktop) whose plugins are the
# shell's libraries. Nothing is compiled here; `pack.sh` makes the folder this script is in.
#
#   RENDERER=gles ./start-bingux-preview.sh
#
# The plugins are libraries of the devkit's compositor process, so they share its environment: the gsettings database below is
# the devkit session's own (Do Not Disturb and the other keys the shell reads or writes are not those of the session this runs in).
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
gnoblin="${GNOBLIN_PREFIX:?set GNOBLIN_PREFIX to the Gnoblin install the libraries were built against}"
export WAYLAND_DISPLAY="${WAYLAND_DISPLAY:-wayland-0}"
export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
unset DISPLAY
export PULSE_SERVER="${PULSE_SERVER:-unix:$XDG_RUNTIME_DIR/pulse/native}"
export PATH="$gnoblin/bin:$PATH"
export DCONF_PROFILE="$here/dconf-profile"
# The plugins' own settings of where they keep state.
export XDG_DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}/bingux-shell-preview"
mkdir -p "$XDG_DATA_HOME"
config=$(mktemp --suffix=.kdl)
trap 'rm -f "$config"' EXIT
sed "s|@DIR@|$here|g" "$here/config.kdl.in" >"$config"
"$gnoblin/bin/gnoblin-devkit" --renderer "${RENDERER:-auto}" --config "$config" "$@" -- foot
