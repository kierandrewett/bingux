#!/usr/bin/env bash
# Packs the preview folder from a release build of the plugin libraries (`cargo build --release` in shell/ with the Gnoblin
# libraries on GNOBLIN_CORE_LIB_DIR and GNOBLIN_STD_LIB_DIR; see tests/desktop/shell-session.sh):
#
#   shell/preview/pack.sh TARGET_DIR OUT_DIR
#
# OUT_DIR gets lib/ (the libraries), config.kdl.in, dconf-profile and start-bingux-preview.sh.
set -euo pipefail
target=${1:?usage: pack.sh TARGET_DIR OUT_DIR}
out=${2:?usage: pack.sh TARGET_DIR OUT_DIR}
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
mkdir -p "$out/lib"
for crate in wallpaper notifications osd switcher window_tools window_frames window_motion control_centre; do
    install -m 0755 "$target/release/libbingux_shell_$crate.so" "$out/lib/"
done
install -m 0644 "$here/config.kdl.in" "$here/dconf-profile" "$out/"
install -m 0755 "$here/start-bingux-preview.sh" "$out/"
