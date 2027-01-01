#!/usr/bin/env bash
# Build what a devkit preview ships (the shell plugins, the services and helpers, the lock screen and the apps) in one command, and
# collect the files in a folder. Release profile, so a preview runs the code that ships; nothing here is installed.
#
#   scripts/build-preview.sh OUT_DIR
#
# Environment:
#   CARGO_TARGET_DIR   the folder that holds the three target directories. Keep it between previews: the third-party
#                      crates then build once (default: build/preview-target)
#   GNOBLIN_PREFIX     a Gnoblin install whose libgnoblin-{core,std,services}.so.1 the plugins link. Unset links the
#                      generated stubs, which is what the packages do.
#   SKIA_BINARIES_URL  where freya-skia-bindings fetches its prebuilt Skia archive ({key} is the archive's name). Unset
#                      uses the archives published as a release asset of this repository, so the build never
#                      compiles Skia (CONTRIBUTING.md, "Preview builds").
#
# Three builds run at once, each with its own target directory, because one directory serialises every cargo run in it and
# most of a preview build is one rustc process at a time (bingux-ui is a single crate of 330,000 lines, and it builds once
# per kind of program). The plugins and the lock screen draw without a window system and share one directory, the apps
# (which open windows) another, the two services a third. The apps and the plugins need different Cargo features of
# bingux-ui and Freya, so they share only the third-party crates that no feature changes; the price is about 20% more
# compiler work than one shared directory, for about half the wall time on 8 cores.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

out="${1:?usage: scripts/build-preview.sh OUT_DIR}"
out="$(realpath -m "$out")"
base="$(realpath -m "${CARGO_TARGET_DIR:-$root/build/preview-target}")"
export CARGO_INCREMENTAL=0
unset CARGO_TARGET_DIR

if [ -n "${GNOBLIN_PREFIX:-}" ]; then
    export GNOBLIN_CORE_LIB_DIR="$GNOBLIN_PREFIX/lib" GNOBLIN_STD_LIB_DIR="$GNOBLIN_PREFIX/lib" GNOBLIN_SERVICES_LIB_DIR="$GNOBLIN_PREFIX/lib"
fi
skia_default='https://github.com/kierandrewett/bingux/releases/download/skia-binaries-746613b43b596b9d2114/skia-binaries-{key}.tar.gz'
export SKIA_BINARIES_URL="${SKIA_BINARIES_URL:-$skia_default}"

log() { printf '[preview %s] %s\n' "$(date +%T)" "$*"; }

# The plugins are the crates under shell/plugins except the `hello` example, and the client tool.
plugins=()
for dir in shell/plugins/*/; do
    name="$(basename "$dir")"
    [ "$name" = hello ] || plugins+=(-p "bingux-shell-$name")
done
plugins+=(-p bingux-shell-client)

build() { # TARGET_SUBDIR JOBS MANIFEST [CARGO ARGS]
    local dir=$1 jobs=$2 manifest=$3
    shift 3
    CARGO_TARGET_DIR="$base/$dir" cargo build --release -j "$jobs" --manifest-path "$manifest" "$@"
}

log "building: shell plugins and lock screen, apps, services"
pids=()
(build shell 4 shell/Cargo.toml "${plugins[@]}" && build shell 4 shell/lock/Cargo.toml) &
pids+=($!)
(build apps 4 apps/calendar/Cargo.toml && build apps 4 apps/files/Cargo.toml && build apps 4 apps/settings/Cargo.toml) &
pids+=($!)
# bingux-helper is how the plugins start apps and previews. bzip2-sys links the system libbz2 when pkg-config finds one, and a
# Debian libbz2 carries a soname that no other distribution has, so the helper is built with the bundled copy.
(build services 2 services/statusd/Cargo.toml && build services 2 services/searchd/Cargo.toml &&
    BZIP2_NO_PKG_CONFIG=1 build services 2 services/helper/Cargo.toml) &
pids+=($!)
failed=0
for pid in "${pids[@]}"; do wait "$pid" || failed=1; done
[ "$failed" = 0 ] || {
    log "a build failed"
    exit 1
}

log "audio meter and image clipboard"
mkdir -p "$base/shell/release" "$base/clipboard"
read -ra pulse_flags <<<"$(pkg-config --cflags --libs libpulse)"
read -ra wayland_flags <<<"$(pkg-config --cflags --libs wayland-client)"
${CC:-cc} -std=c11 -D_POSIX_C_SOURCE=200809L -O2 -Wall -Wextra -Werror helpers/audio-meter/main.c \
    -o "$base/shell/release/bingux-audio-meter" "${pulse_flags[@]}"

log "collecting into $out"
rm -rf "$out"
mkdir -p "$out/lib" "$out/bin" "$out/libexec/bingux"
cp "$base"/shell/release/libbingux_shell_*.so "$out/lib/"
cp "$base/shell/release/bingux-shell-client" "$out/libexec/bingux/"
wayland-scanner client-header helpers/image-clipboard/ext-data-control-v1.xml "$base/clipboard/ext-data-control-v1-client-protocol.h"
wayland-scanner private-code helpers/image-clipboard/ext-data-control-v1.xml "$base/clipboard/ext-data-control-v1-protocol.c"
${CC:-cc} -std=c11 -D_POSIX_C_SOURCE=200809L -O2 -Wall -Wextra -Werror helpers/image-clipboard/main.c \
    "$base/clipboard/ext-data-control-v1-protocol.c" -I"$base/clipboard" \
    -o "$base/clipboard/bingux-image-clipboard" "${wayland_flags[@]}"
cp "$base/shell/release/bingux-lock" "$base/shell/release/bingux-audio-meter" "$out/bin/"
cp "$base/apps/release"/bingux-{calendar,files,settings} "$out/bin/"
cp "$base/services/release"/bingux-{statusd,searchd,helper} "$out/bin/"
cp "$base/clipboard/bingux-image-clipboard" "$out/libexec/bingux/"
strip "$out"/lib/*.so "$out"/bin/* "$out"/libexec/bingux/*

# Every program must find its libraries on this machine. The plugins' libgnoblin-*.so.1 belong to the Gnoblin that loads them.
missing="$(ldd "$out"/bin/* "$out"/libexec/bingux/* | grep 'not found' || true)"
[ -z "$missing" ] || {
    printf '%s\n' "$missing" >&2
    log "a program has a missing library"
    exit 1
}
log "done"
