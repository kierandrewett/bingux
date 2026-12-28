"""Where each crate or component lives, by the name the build scripts use.

Code that used to build the path `packages/<name>` asks here instead. Add an entry
when a crate is added, moved or renamed; `scripts/check-layout.py` fails when this
table and the tree disagree.
"""

from pathlib import Path

CRATE_DIRS = {
    "bingux-settings": "apps/settings",
    "bingux-files-app": "apps/files",
    "bingux-calculator-app": "apps/calculator",
    "bingux-calc": "crates/calc",
    "bingux-weather-app": "apps/weather",
    "bingux-text-editor": "apps/text-editor",
    "bingux-text": "crates/text",
    "bingux-preview": "apps/preview",
    "bingux-calendar": "apps/calendar",
    "bingux-calendar-core": "crates/calendar",
    "bingux-browser": "apps/browser",
    "bingux-taxonomy": "apps/taxonomy",
    "bingux-media-app": "apps/media",
    "bingux-media": "crates/media",
    "bingux-ui": "crates/ui",
    "bingux-files": "crates/files",
    "bingux-weather": "crates/weather",
    "bingux-preview-core": "crates/preview-core",
    "bingux-search": "crates/search",
    "bingux-data-usage": "crates/data-usage",
    "bingux-system": "crates/system",
    "bingux-sni": "crates/sni",
    "bingux-statusd-client": "crates/statusd-client",
    "bingux-config": "crates/config",
    "bingux-searchd": "services/searchd",
    "bingux-statusd": "services/statusd",
    "bingux-session": "services/session",
    "bingux-helper": "services/helper",
    "bingux-portal": "services/portal",
    "bingux-preview-host": "services/preview-host",
    "bingux-audio-effects": "services/audio-effects",
    "bsm": "bsm/core",
    "bsm-appearance": "bsm/appearance",
    "bsm-compositor": "bsm/compositor",
    "bsm-helper": "bsm/helper",
    "bsm-host": "bsm/host",
    "bsm-manager": "bsm/manager",
    "bsm-proto": "bsm/proto",
    "bingux-effects": "native/effects",
    "bingux-text-layout": "native/text-layout",
    "bingux-wayland-sync": "native/wayland-sync",
    "bingux-audio-meter": "helpers/audio-meter",
    "bingux-image-clipboard": "helpers/image-clipboard",
    "bingux-shell": "shell/runtime",
    "bingux-quickshell": "shell/quickshell-patches",
    "bingux-qmltermwidget": "shell/qmltermwidget",
    "binguxctl": "tools/binguxctl",
    "vendor": "vendor",
}


def crate_dir(root: Path, name: str) -> Path:
    """The directory of crate or component `name` below the repository `root`."""
    return root / CRATE_DIRS[name]
