#!/usr/bin/env python3
"""Install or stage the standalone shell and helpers."""

import argparse
import hashlib
import json
import re
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import sys
import tempfile
import time


# Command names that start a Bingux shell surface. Each is a symlink to
# bingux-shell, which maps the name to a mode (see shell/runtime). `bingux-lock` is not one:
# the lock screen is a program of its own (shell/lock).
SHELL_COMMANDS = (
    "bingux",
    "bingux-popouts",
    "bingux-search-ui",
    "bingux-switcher-ui",
)

# What only the Bingux OS image needs: the login screen's programs and system files. `make install` adds them with --os-image
# (OS_IMAGE=1); the `bingux` package and a user install do not have them. The greeter itself is a plugin (SHELL_PLUGINS).
OS_SHELL_COMMANDS = ()
OS_USER_UNITS = (
    "bingux-greeter-export.service",
    "bingux-greeter-export.path",
    "bingux-bsm-publish.service",
    "bingux-bsm-publish.path",
)

# The shell's surfaces that are Gnoblin plugins: shell/plugins/<name>, built as libbingux_shell_<name>.so (the crate's `[lib]` name,
# dashes as underscores) and installed beside the QML directory, in `lib/bingux/plugins`. A plugin runs only when gnoblin/bingux.kdl
# has its block with its `path`: a plugin added here gets its block there in the same change (tests/standalone-install.py fails on
# one without the other). `hello` is the host's worked example and ships nowhere.
SHELL_PLUGINS = (
    "capture",
    "control-centre",
    "desktop-items",
    "dock",
    "emoji",
    "greetd-greeter",
    "installer",
    "notifications",
    "osd",
    "search",
    "sidebar",
    "switcher",
    "top-bar",
    "wallpaper",
    "window-frames",
    "window-tools",
)

# Plugins that ship in the same directory but run in a session of their own, with their block in that session's config (the login
# greeter's, gnoblin/greeter.kdl; the live installer's, distro/installer/gnoblin/installer.kdl), not in gnoblin/bingux.kdl: the
# desktop session must not start them.
OWN_SESSION_PLUGINS = ("greetd-greeter", "installer")

# The lines the user's config.kdl gets. Gnoblin reads `conf.d/*.kdl` beside the file that includes it, which is where the installer
# links bingux.kdl and where a user's own drop-ins go. The include stands at the top of config.kdl so that a line of the user's own,
# which follows it, wins.
GNOBLIN_INCLUDE = 'include "conf.d/*.kdl"'
GNOBLIN_INCLUDE_COMMENT = "// Bingux: the session's plugins, shortcuts and autostart (conf.d/bingux.kdl). `make uninstall-user` removes these two lines."


def install(source, destination, executable=False):
    destination.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(source, destination)
    # A script that names its interpreter is executable; packaging tools reject
    # a `#!` file without the bit.
    if not executable:
        with open(source, "rb") as handle:
            executable = handle.read(2) == b"#!"
    destination.chmod(0o755 if executable else 0o644)


def plugin_dir(qml):
    """Where the plugin libraries go: beside the QML directory (`lib/bingux/plugins` for `lib/bingux/qml`)."""
    return qml.parent / "plugins"


def default_user_prefix():
    data_home = Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share")
    return data_home / "bingux"


def validate_prefix(parser, prefix):
    if not prefix.is_absolute():
        parser.error("prefix must be absolute")
    if any(c.isspace() or c in '%"\\' for c in str(prefix)):
        parser.error("prefix must not contain whitespace, percent signs, quotes or backslashes")


def write_launcher(path, contents):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(contents)
    path.chmod(0o755)


def resolve_tool(name):
    """Absolute path of a desktop tool the shell calls, resolved at install time.

    Package builds run in a build root that lacks runtime tools, so a missing
    tool falls back to the distribution path the package depends on.
    """
    path = shutil.which(name)
    if path is None:
        path = f"/usr/bin/{name}"
        print(f"install-shell: {name} is not on PATH; the search config will use {path}", file=sys.stderr)
    return path


def systemctl_user(arguments, check=True):
    command = ["systemctl", "--user", *arguments]
    try:
        result = subprocess.run(
            command,
            capture_output=True,
            text=True,
            check=False,
        )
    except OSError as error:
        if not check:
            return subprocess.CompletedProcess(command, 127, "", str(error))
        raise ValueError(f"could not run systemctl --user: {error}") from error
    if check and result.returncode != 0:
        detail = (result.stderr or result.stdout).strip()
        command_text = "systemctl --user " + " ".join(arguments)
        raise ValueError(f"{command_text} failed ({result.returncode}): {detail or 'no diagnostic'}")
    return result


def release_gnome_input_source_bindings():
    """Release GNOME's bindings so Bingux can own layout switching."""
    for key in ("switch-input-source", "switch-input-source-backward"):
        try:
            subprocess.run(
                ["gsettings", "set", "org.gnome.desktop.wm.keybindings", key, "[]"],
                check=False,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
        except OSError:
            # Minimal sessions may not ship gsettings. The compositor-side
            # shortcut remains optional there, so installation can continue.
            pass


def configure_bingux_units():
    """Keep helper daemons in systemd and the shell's surfaces in Gnoblin's plugins (conf.d/bingux.kdl)."""
    systemctl_user(
        [
            "disable",
            # Older source installs used this generic unit for every Bingux
            # surface. Keep it from starting a second shell beside the plugins;
            # the caller keeps an already-running shell alive until its
            # replacement is ready.
            "quickshell.service",
            "bingux.service",
            "bingux-search-ui.service",
            "bingux-switcher-ui.service",
        ],
        check=False,
    )
    systemctl_user(["enable", "bingux.target"])
    if systemctl_user(["is-active", "--quiet", "gnoblin-session.target"], check=False).returncode == 0:
        systemctl_user(["start", "bingux.target"])


def migrate_legacy_search_launcher(prefix):
    config_home = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")
    path = config_home / "bingux/search.json"
    if not path.exists():
        return
    subprocess.run(
        [
            sys.executable,
            str(prefix / "libexec/bingux/shell/migrate-search-config.py"),
            str(path),
            str(prefix / "bin/bingux-helper"),
            str(Path(sys.executable)),
            str(prefix / "libexec/bingux/shell/steam-games.py"),
        ],
        check=True,
    )


def catalogues(source):
    """Every Fluent catalogue (bingux-ui's and each app's) with its path below
    share/bingux/locale: `<language>/<domain>.ftl`. The en-US source is compiled
    into each program too; installing it lets a translator compare against it."""
    roots = [source / "crates/ui/locale"] + sorted((source / "apps").glob("*/locale"))
    return [(path, path.relative_to(root)) for root in roots if root.is_dir() for path in sorted(root.glob("*/*.ftl"))]


def build_payload(source, build, prefix, qml, target, managed=False, cargo=None, os_image=False):
    """Install payload files and return their paths relative to prefix.

    `os_image` adds the login screen and its system files, which only Bingux OS uses.

    `cargo` is the Cargo target directory that holds `release/` (default
    BUILD/cargo).
    """
    cargo = cargo or build / "cargo"
    payload = {
        build / "effects/libbinguxeffects.so": qml / "Bingux/Effects/libbinguxeffects.so",
        source / "native/effects/qmldir": qml / "Bingux/Effects/qmldir",
        build / "wayland-sync/libbinguxwaylandsync.so": qml / "Bingux/Wayland/libbinguxwaylandsync.so",
        source / "native/wayland-sync/qmldir": qml / "Bingux/Wayland/qmldir",
        build / "text/libbinguxtext.so": qml / "Bingux/Text/libbinguxtext.so",
        source / "native/text-layout/qmldir": qml / "Bingux/Text/qmldir",
        build / "bingux-shell/quickshell/src/bingux-shell": prefix / "bin/bingux-shell",
        build / "bingux-shell.sxa": qml.parent / "bingux-shell.sxa",
        build / "bingux-audio-meter": prefix / "bin/bingux-audio-meter",
        build / "bingux-image-clipboard": prefix / "libexec/bingux/bingux-image-clipboard",
        # What the shell plugins start when they need the screen's pixels or have to type into another app (`shell/tools/client`).
        cargo / "release/bingux-shell-client": prefix / "libexec/bingux/bingux-shell-client",
        cargo / "release/bingux-config": prefix / "bin/bingux-config",
        cargo / "release/bingux-helper": prefix / "bin/bingux-helper",
        cargo / "release/bingux-searchd": prefix / "bin/bingux-searchd",
        cargo / "release/bingux-statusd": prefix / "bin/bingux-statusd",
        cargo / "release/bingux-session": prefix / "bin/bingux-session",
        # The lock screen: the program that draws it and checks the password (shell/lock). It is not bingux-shell.
        cargo / "release/bingux-lock": prefix / "bin/bingux-lock",
        cargo / "release/xdg-desktop-portal-bingux": prefix / "libexec/bingux/xdg-desktop-portal-bingux",
        cargo / "release/bingux-global-shortcuts": prefix / "libexec/bingux/bingux-global-shortcuts",
        cargo / "release/bingux-settings": prefix / "bin/bingux-settings",
        # Sound effects: the engine Settings starts. It hosts published plugins
        # (see docs/audio-effects.md) and installs none.
        cargo / "release/bingux-effects": prefix / "bin/bingux-effects",
        source / "apps/settings/bingux-settings.desktop": prefix / "share/applications/bingux-settings.desktop",
        source / "apps/settings/bingux-settings.svg": prefix / "share/icons/hicolor/scalable/apps/bingux-settings.svg",
        cargo / "release/bingux-files": prefix / "bin/bingux-files",
        source / "apps/files/bingux-files.desktop": prefix / "share/applications/bingux-files.desktop",
        source / "apps/files/bingux-files.svg": prefix / "share/icons/hicolor/scalable/apps/bingux-files.svg",
        cargo / "release/bingux-calculator": prefix / "bin/bingux-calculator",
        source / "apps/calculator/bingux-calculator.desktop": prefix / "share/applications/bingux-calculator.desktop",
        source / "apps/calculator/bingux-calculator.svg": prefix
        / "share/icons/hicolor/scalable/apps/bingux-calculator.svg",
        cargo / "release/bingux-weather": prefix / "bin/bingux-weather",
        source / "apps/weather/bingux-weather.desktop": prefix / "share/applications/bingux-weather.desktop",
        source / "apps/weather/bingux-weather.svg": prefix / "share/icons/hicolor/scalable/apps/bingux-weather.svg",
        cargo / "release/bingux-text-editor": prefix / "bin/bingux-text-editor",
        source / "apps/text-editor/bingux-text-editor.desktop": prefix
        / "share/applications/bingux-text-editor.desktop",
        source / "apps/text-editor/bingux-text-editor.svg": prefix
        / "share/icons/hicolor/scalable/apps/bingux-text-editor.svg",
        cargo / "release/bingux-media": prefix / "bin/bingux-media",
        source / "apps/media/bingux-media.desktop": prefix / "share/applications/bingux-media.desktop",
        source / "apps/media/bingux-media.svg": prefix / "share/icons/hicolor/scalable/apps/bingux-media.svg",
        cargo / "release/bingux-preview": prefix / "bin/bingux-preview",
        source / "apps/preview/bingux-preview.desktop": prefix / "share/applications/bingux-preview.desktop",
        source / "apps/preview/bingux-preview.svg": prefix / "share/icons/hicolor/scalable/apps/bingux-preview.svg",
        cargo / "release/bingux-calendar": prefix / "bin/bingux-calendar",
        source / "apps/calendar/bingux-calendar.desktop": prefix / "share/applications/bingux-calendar.desktop",
        source / "apps/calendar/bingux-calendar.svg": prefix / "share/icons/hicolor/scalable/apps/bingux-calendar.svg",
        cargo / "release/bingux-taxonomy": prefix / "bin/bingux-taxonomy",
        # The helper Files and Preview run for films, songs, PDFs and the pictures their own codecs
        # do not read; found beside the application.
        cargo / "release/bingux-preview-host": prefix / "bin/bingux-preview-host",
        source / "apps/taxonomy/bingux-taxonomy.desktop": prefix / "share/applications/bingux-taxonomy.desktop",
        source / "apps/taxonomy/bingux-taxonomy.svg": prefix / "share/icons/hicolor/scalable/apps/bingux-taxonomy.svg",
        # Tells bingux-searchd that Settings exposes search: its program (opens a
        # hit's address) and its id. See design/search.md section 8.
        source / "data/search-apps/bingux-settings.json": prefix / "share/bingux/search-apps/bingux-settings.json",
        # The session's config.kdl includes it: Gnoblin's bundled lock screen off, because bingux-lock draws it.
        source / "gnoblin/bingux.kdl": prefix / "share/gnoblin/conf.d/bingux.kdl",
        source / "data/portal/bingux.portal": prefix / "share/xdg-desktop-portal/portals/bingux.portal",
        source / "data/portal/org.freedesktop.impl.portal.desktop.bingux.service": prefix
        / "share/dbus-1/services/org.freedesktop.impl.portal.desktop.bingux.service",
        source / "data/portal/org.gnoblin.Shell.GlobalShortcutsProvider.service": prefix
        / "share/dbus-1/services/org.gnoblin.Shell.GlobalShortcutsProvider.service",
        # Enables bingux.target for every user; see data/systemd/90-bingux.preset.
        source / "data/systemd/90-bingux.preset": prefix / "lib/systemd/user-preset/90-bingux.preset",
    }
    if os_image:
        payload.update(
            {
                source / "scripts/bingux-greeter-session": prefix / "bin/bingux-greeter-session",
                source / "scripts/bingux-bsm-greeter": prefix / "bin/bingux-bsm-greeter",
                # The program the wrapper starts: a layer-shell client that draws with bingux-ui (shell/greeter).
                cargo / "release/bingux-bsm-greeter": prefix / "libexec/bingux/bingux-bsm-greeter",
                source / "gnoblin/greeter.kdl": prefix / "share/bingux/greeter/gnoblin.kdl",
                source / "data/os/greetd/config.toml": prefix / "share/bingux/greeter/greetd.toml",
                source / "data/os/polkit/50-bingux-greeter.rules": prefix
                / "share/polkit-1/rules.d/50-bingux-greeter.rules",
                source / "data/os/tmpfiles/bingux-greeter.conf": prefix / "lib/tmpfiles.d/bingux-greeter.conf",
                source / "data/os/systemd/bingux.target.d/10-bingux-os.conf": prefix
                / "lib/systemd/user/bingux.target.d/10-bingux-os.conf",
            }
        )
    for path in sorted((source / "data/metainfo").glob("*.metainfo.xml")):
        payload[path] = prefix / "share/metainfo" / path.name
    for path, relative in catalogues(source):
        payload[path] = prefix / "share/bingux/locale" / relative
    for path in sorted((source / "data/man").glob("*.1")):
        payload[path] = prefix / "share/man/man1" / path.name
    # The surfaces that are Gnoblin plugins: libraries the compositor loads, from the Cargo build of shell/ (`make shell-plugins`).
    for name in SHELL_PLUGINS:
        library = "libbingux_shell_" + name.replace("-", "_") + ".so"
        payload[cargo / "release" / library] = plugin_dir(qml) / library
    missing = [str(path) for path in payload if not path.is_file()]
    if missing:
        raise ValueError("run make first; missing: " + ", ".join(missing))

    installed = []

    def copy(source_path, destination, executable=False):
        install(source_path, target(destination), executable)
        try:
            installed.append(destination.relative_to(prefix))
        except ValueError:
            # QMLDIR is allowed to be outside PREFIX for package builders.
            installed.append(destination)

    def write_generated(destination, text, executable=False):
        destination_path = target(destination)
        destination_path.parent.mkdir(parents=True, exist_ok=True)
        destination_path.write_text(text)
        if executable:
            destination_path.chmod(0o755)
        installed.append(destination.relative_to(prefix))

    # The shell's icons are the Bingux set (shell/bingux/icons, inside the shell archive);
    # only their licence is installed beside the others.
    copy(source / "shell/bingux/icons/COPYING", prefix / "share/licenses/bingux/icons/COPYING")

    # The QML, scripts and assets travel in the shell archive next to the QML
    # plugins; bingux-shell unpacks it per user. The Python helpers the shell
    # spawns are plain files under libexec, found through BINGUX_HELPER_DIR.
    helpers = prefix / "libexec/bingux/shell"
    for path in sorted((source / "shell/bingux").glob("*.py")):
        copy(path, helpers / path.name)
    for path, destination in payload.items():
        executable = (
            destination.parent == prefix / "bin"
            or destination.suffix == ".so"
            or destination
            in (
                prefix / "libexec/bingux/bingux-image-clipboard",
                prefix / "libexec/bingux/bingux-shell-client",
                prefix / "libexec/bingux/xdg-desktop-portal-bingux",
                prefix / "libexec/bingux/bingux-global-shortcuts",
            )
        )
        if path == source / "data/search-apps/bingux-settings.json":
            destination_path = target(destination)
            destination_path.parent.mkdir(parents=True, exist_ok=True)
            destination_path.write_text(path.read_text().replace("@BINDIR@", str(prefix / "bin")))
            installed.append(destination.relative_to(prefix))
        elif path == source / "gnoblin/bingux.kdl":
            # The file names the packaged locations: the plugin libraries and the programs Gnoblin starts. GDM does not
            # necessarily include the user's command-link folder in PATH, so this install's own paths are written in.
            generated = path.read_text()
            # The `prefix` of the blocks of plugins that start programs: this install's own, written as the setting says.
            generated = re.sub(
                r'(?m)^(\s+prefix )"/usr"$', lambda match: match.group(1) + json.dumps(str(prefix)), generated
            )
            generated = generated.replace("/usr/lib/bingux/plugins/", str(plugin_dir(qml)) + "/")
            generated = generated.replace("/usr/libexec/bingux/", str(prefix / "libexec/bingux") + "/")
            generated = generated.replace("/usr/bin/", str(prefix / "bin") + "/")
            write_generated(destination, generated)
        elif path == source / "gnoblin/greeter.kdl":
            # The greeter account has no shell profile; the plugins and the programs the session starts are named by this install's
            # paths, as gnoblin/bingux.kdl's are.
            generated = path.read_text()
            generated = re.sub(
                r'(?m)^(\s+prefix )"/usr"$', lambda match: match.group(1) + json.dumps(str(prefix)), generated
            )
            generated = generated.replace("/usr/lib/bingux/plugins/", str(plugin_dir(qml)) + "/")
            generated = generated.replace("/usr/local/bin/", str(prefix / "bin") + "/")
            write_generated(destination, generated)
        elif path in (
            source / "data/portal/org.freedesktop.impl.portal.desktop.bingux.service",
            source / "data/portal/org.gnoblin.Shell.GlobalShortcutsProvider.service",
        ):
            # D-Bus activation runs the installed backend, so Exec must follow the prefix.
            write_generated(
                destination,
                path.read_text().replace("/usr/libexec/bingux", str(prefix / "libexec/bingux")),
            )
        elif path == source / "scripts/bingux-bsm-greeter":
            write_generated(
                destination,
                path.read_text().replace("PREFIX=/usr/local\n", "PREFIX=" + shlex.quote(str(prefix)) + "\n"),
                executable=True,
            )
        elif path == source / "scripts/bingux-greeter-session":
            write_generated(
                destination,
                path.read_text()
                .replace(
                    "GREETER_CONFIG=/usr/local/share/bingux/greeter/gnoblin.kdl",
                    "GREETER_CONFIG=" + shlex.quote(str(prefix / "share/bingux/greeter/gnoblin.kdl")),
                )
                .replace(
                    "SESSION_BIN=/usr/local/bin/bingux-session",
                    "SESSION_BIN=" + shlex.quote(str(prefix / "bin/bingux-session")),
                ),
                executable=True,
            )
        else:
            copy(path, destination, executable)
    copy(source / "tools/binguxctl/binguxctl.py", prefix / "libexec/bingux/binguxctl.py")
    if managed:
        copy(source / "scripts/install-shell.py", prefix / "libexec/bingux/install-shell.py", True)

    # Each shell surface is bingux-shell under another name; the binary reads
    # argv[0] and sets its own environment. Scripts that are not the shell
    # keep a small launcher so binguxctl and the uninstaller find their files.
    for name in SHELL_COMMANDS + (OS_SHELL_COMMANDS if os_image else ()):
        link = target(prefix / "bin" / name)
        link.parent.mkdir(parents=True, exist_ok=True)
        if link.is_symlink() or link.exists():
            link.unlink()
        link.symlink_to("bingux-shell")
        installed.append(Path("bin") / name)
    common = "#!/bin/sh\nset -eu\n"
    common += "export BINGUX_PYTHON=${BINGUX_PYTHON:-" + shlex.quote(str(Path(sys.executable))) + "}\n"
    wrappers = {
        # binguxctl speaks to the running session through gnoblinctl, which finds the session by its own environment.
        "binguxctl": 'exec "$BINGUX_PYTHON" ' + shlex.quote(str(prefix / "libexec/bingux/binguxctl.py")) + ' "$@"\n',
    }
    if managed:
        wrappers["bingux-uninstall"] = (
            'exec "$BINGUX_PYTHON" '
            + shlex.quote(str(prefix / "libexec/bingux/install-shell.py"))
            + " --user --uninstall --prefix "
            + shlex.quote(str(prefix))
            + "\n"
        )
    for name, command in wrappers.items():
        write_launcher(target(prefix / "bin" / name), common + command)
        installed.append(Path("bin") / name)

    config = target(prefix / "share/bingux/search.json")
    config.parent.mkdir(parents=True, exist_ok=True)
    config.write_text(
        json.dumps(
            {
                "protocolVersion": 1,
                "commands": {
                    # The daemon validates the executable path before it starts.
                    # Use the interpreter that ran this installer so the command
                    # remains valid when the user does not have python3 on PATH.
                    "applicationLauncher": [str(prefix / "bin/bingux-helper"), "launch-application"],
                    "steamGameCatalog": [str(Path(sys.executable)), str(helpers / "steam-games.py"), "--search"],
                    "fileOpener": [resolve_tool("xdg-open")],
                    "clipboard": [resolve_tool("wl-copy")],
                },
            },
            indent=2,
        )
        + "\n"
    )
    installed.append(Path("share/bingux/search.json"))

    search_service = prefix / "libexec/bingux/search-service"
    search_migrator = helpers / "migrate-search-config.py"
    steam_game_catalog = helpers / "steam-games.py"
    write_launcher(
        target(search_service),
        "#!/bin/sh\nset -eu\n"
        + 'config="${XDG_CONFIG_HOME:-${HOME:?}/.config}/bingux/search.json"\n'
        + '[ -f "$config" ] || config='
        + shlex.quote(str(prefix / "share/bingux/search.json"))
        + "\n"
        + shlex.quote(str(Path(sys.executable)))
        + " "
        + shlex.quote(str(search_migrator))
        + ' "$config" '
        + shlex.quote(str(prefix / "bin/bingux-helper"))
        + " "
        + shlex.quote(str(Path(sys.executable)))
        + " "
        + shlex.quote(str(steam_game_catalog))
        + "\n"
        + "exec "
        + shlex.quote(str(prefix / "bin/bingux-searchd"))
        + ' --config "$config"\n',
    )
    search_command = target(prefix / "bin/bingux-search-service")
    write_launcher(
        search_command,
        "#!/bin/sh\nset -eu\nexec " + shlex.quote(str(prefix / "libexec/bingux/search-service")) + ' "$@"\n',
    )
    installed.append(Path("libexec/bingux/search-service"))
    installed.append(Path("bin/bingux-search-service"))
    unit_sources = sorted((source / "data/systemd").glob("bingux*.service"))
    unit_sources.append(source / "data/systemd/xdg-desktop-portal-bingux.service")
    unit_sources.append(source / "data/systemd/bingux.target")
    if os_image:
        unit_sources += [source / "data/os/systemd" / name for name in OS_USER_UNITS]
    for unit_source in unit_sources:
        unit = unit_source.read_text()
        unit = unit.replace("/usr/bin", str(prefix / "bin"))
        unit = unit.replace("/usr/libexec/bingux", str(prefix / "libexec/bingux"))
        unit = unit.replace("/usr/lib64/bingux/qml", str(qml))
        unit_path = target(prefix / "lib/systemd/user" / unit_source.name)
        unit_path.parent.mkdir(parents=True, exist_ok=True)
        unit_path.write_text(unit)
        installed.append(Path("lib/systemd/user") / unit_source.name)
    return installed


def integration_paths(prefix, managed=False):
    names = (
        "bingux-shell",
        *SHELL_COMMANDS,
        "bingux-lock",
        "bingux-search-service",
        "binguxctl",
    )
    if managed:
        names += ("bingux-uninstall",)
    units = (
        "bingux.target",
        "bingux.service",
        "bingux-searchd.service",
        "bingux-statusd.service",
        "bingux-search-ui.service",
        "bingux-switcher-ui.service",
        "bingux-lock.service",
        "xdg-desktop-portal-bingux.service",
        "bingux-global-shortcuts.service",
    )
    bin_dir = Path(os.environ.get("XDG_BIN_HOME") or Path.home() / ".local/bin")
    config_dir = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")
    unit_dir = config_dir / "systemd/user"
    links = (
        [(bin_dir / name, prefix / "bin" / name) for name in names]
        + [(unit_dir / name, prefix / "lib/systemd/user" / name) for name in units]
        + [
            (config_dir / "gnoblin/conf.d/bingux.kdl", prefix / "share/gnoblin/conf.d/bingux.kdl"),
        ]
    )
    return links


def ensure_integration_is_safe(paths):
    for link, target_path in paths:
        if link.exists() and (not link.is_symlink() or link.resolve() != target_path.resolve()):
            raise ValueError(f"refusing to replace existing file: {link}")


def migrate_legacy_bingux_paths(paths):
    """Back up only the obsolete pre-managed-install Bingux files.

    Earlier source installs wrote regular unit files which were tied to the
    removed org.gnoblin.Shell.target. The managed installer now owns symlinks
    for these same names. Preserve those exact legacy files beside the unit
    before checking whether the managed links are safe to create.
    """
    marker = "org.gnoblin.Shell.target"
    timestamp = time.strftime("%Y%m%dT%H%M%S", time.gmtime())
    for link, target_path in paths:
        if not link.name.startswith("bingux") or link.is_symlink() or not link.exists():
            continue
        if not link.is_file():
            continue
        if link.parent.name == "user":
            try:
                contents = link.read_text()
            except UnicodeDecodeError:
                continue
            if marker not in contents:
                continue
        elif link.parent.name != "bin":
            continue
        backup = link.with_name(link.name + f".legacy-{timestamp}.bak")
        if backup.exists():
            raise ValueError(f"legacy Bingux unit backup already exists: {backup}")
        link.rename(backup)
        print(f"Backed up legacy Bingux path: {backup}")


def migrate_legacy_quickshell_unit():
    """Retire the old all-in-one Bingux shell service without losing it.

    A disabled unit can still be pulled in by an old session target, which
    leaves two complete Bingux shells mapped at once. Only migrate the exact
    historical Bingux unit shape; an unrelated user Quickshell service stays
    untouched.
    """
    config_home = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")
    unit = config_home / "systemd/user/quickshell.service"
    if unit.is_symlink() or not unit.is_file():
        return
    try:
        contents = unit.read_text()
    except UnicodeDecodeError:
        return
    markers = (
        "Description=Bingux Quickshell desktop",
        "PartOf=org.gnoblin.Shell.target",
        "--path ",
        "/bingux",
    )
    if not all(marker in contents for marker in markers):
        return
    timestamp = time.strftime("%Y%m%dT%H%M%S", time.gmtime())
    backup = unit.with_name(unit.name + f".legacy-{timestamp}.bak")
    if backup.exists():
        raise ValueError(f"legacy Quickshell unit backup already exists: {backup}")
    unit.rename(backup)
    print(f"Backed up legacy Quickshell unit: {backup}")


def session_config_path():
    config_dir = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")
    return config_dir / "gnoblin/config.kdl"


def ensure_session_config():
    """Make the user's config.kdl include conf.d/*.kdl, where bingux.kdl is linked.

    The include goes at the top, so the user's own lines, which follow it, win. A file that has the line already is left as it
    is (the line is never written twice); a missing file is created.
    """
    path = session_config_path()
    block = GNOBLIN_INCLUDE_COMMENT + "\n" + GNOBLIN_INCLUDE + "\n"
    if path.exists():
        if not path.is_file():
            raise ValueError(f"refusing to replace existing Gnoblin config: {path}")
        contents = path.read_text()
        if any(line.strip() == GNOBLIN_INCLUDE for line in contents.split("\n")):
            return
        path.write_text(block + ("\n" + contents if contents.strip() else ""))
        return
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(block)


def remove_session_config():
    """Take out the two lines `ensure_session_config` wrote, and the file when nothing else is left in it.

    An include the user wrote themselves, with no Bingux comment above it, stays.
    """
    path = session_config_path()
    if not path.is_file():
        return
    lines = path.read_text().split("\n")
    kept = []
    index = 0
    removed = False
    while index < len(lines):
        if (
            lines[index].strip() == GNOBLIN_INCLUDE_COMMENT
            and index + 1 < len(lines)
            and lines[index + 1].strip() == GNOBLIN_INCLUDE
        ):
            index += 2
            removed = True
            continue
        kept.append(lines[index])
        index += 1
    if not removed:
        return
    if kept and kept[0] == "":
        # The blank line that separated the two lines from the user's own.
        kept.pop(0)
    contents = "\n".join(kept)
    if contents.strip():
        path.write_text(contents)
    else:
        path.unlink()


def read_links(manifest_path):
    """The links an earlier install recorded, as (path, target) pairs; none when there is no readable manifest."""
    try:
        manifest = json.loads(manifest_path.read_text())
        return [(Path(link["path"]), Path(link["target"])) for link in manifest.get("links", [])]
    except (OSError, ValueError, KeyError, TypeError, AttributeError):
        return []


def retire_replaced_links(previous, current):
    """Remove the links an earlier install made that this one does not, so an upgrade leaves none dangling."""
    for link, target_path in previous:
        if (link, target_path) not in current and link.is_symlink() and Path(os.readlink(link)) == target_path:
            link.unlink()


def install_user(source, build, prefix, qml, no_systemd, cargo=None):
    manifest_path = prefix / ".bingux-install.json"
    previous_links = read_links(manifest_path)
    if prefix.is_symlink():
        raise ValueError(f"refusing to install through symlink: {prefix}")
    preserved_entries = {"extensions"}
    if prefix.exists() and not manifest_path.is_file():
        unmanaged_entries = [entry.name for entry in prefix.iterdir() if entry.name not in preserved_entries]
        if unmanaged_entries:
            raise ValueError(f"refusing to use existing unmanaged directory: {prefix}")
    prefix.parent.mkdir(parents=True, exist_ok=True)
    links = integration_paths(prefix, managed=True)
    migrate_legacy_bingux_paths(links)
    migrate_legacy_quickshell_unit()
    ensure_integration_is_safe(links)
    staging = Path(tempfile.mkdtemp(prefix=f".{prefix.name}.install-", dir=prefix.parent))
    backup = None
    committed = False
    try:
        installed = build_payload(
            source,
            build,
            prefix,
            qml,
            lambda path: staging / path.relative_to(prefix),
            managed=True,
            cargo=cargo,
        )
        manifest = {
            "format": 1,
            "prefix": str(prefix),
            "files": [str(path) for path in installed],
            "links": [{"path": str(link), "target": str(target_path)} for link, target_path in links],
        }
        (staging / ".bingux-install.json").write_text(json.dumps(manifest, indent=2) + "\n")
        if prefix.exists():
            backup = Path(tempfile.mkdtemp(prefix=f".{prefix.name}.old-", dir=prefix.parent))
            backup.rmdir()
            prefix.rename(backup)
        staging.rename(prefix)
        staging = None
        for link, target_path in links:
            link.parent.mkdir(parents=True, exist_ok=True)
            if link.is_symlink():
                link.unlink()
            link.symlink_to(target_path)
        ensure_session_config()
        retire_replaced_links(previous_links, links)
        release_gnome_input_source_bindings()
        migrate_legacy_search_launcher(prefix)
        if not no_systemd:
            systemctl_user(["daemon-reload"])
            # The target must be visible through its freshly-created unit link
            # before systemd can enable it.
            configure_bingux_units()
        committed = True
    except Exception:
        if staging is not None and staging.exists():
            shutil.rmtree(staging)
        if not committed:
            if prefix.exists():
                shutil.rmtree(prefix)
            if backup is not None and backup.exists():
                backup.rename(prefix)
        elif not no_systemd:
            configure_bingux_units()
        raise
    finally:
        if backup is not None and backup.exists():
            shutil.rmtree(backup)
    print(f"Installed Bingux under {prefix}")
    print("  command links: " + str(Path(os.environ.get("XDG_BIN_HOME") or Path.home() / ".local/bin")))
    if no_systemd:
        print("  helper services: systemd setup skipped (--no-systemd)")
    else:
        print("  helper services: enabled through the systemd user target")
    print("  shell surfaces: Gnoblin plugins that " + str(session_config_path()) + " enables through conf.d/bingux.kdl")
    print("  Gnoblin integration: the plugin libraries and bingux.kdl under the prefix, bingux.kdl linked into conf.d")
    print("  remove with: make uninstall-user USER_PREFIX=" + str(prefix))


def uninstall_user(prefix, no_systemd):
    manifest_path = prefix / ".bingux-install.json"
    if not manifest_path.is_file():
        raise ValueError(f"{prefix} is not a managed Bingux install (missing .bingux-install.json)")
    manifest = json.loads(manifest_path.read_text())
    if manifest.get("format") != 1 or Path(manifest.get("prefix", "")).resolve() != prefix.resolve():
        raise ValueError(f"invalid Bingux install manifest: {manifest_path}")
    if not no_systemd:
        systemctl_user(["disable", "--now", "bingux.target"], check=False)
        systemctl_user(["daemon-reload"], check=False)
    target_path = prefix / "lib/systemd/user/bingux.target"
    unit_dirs = {
        Path(link["path"]).parent for link in manifest.get("links", []) if Path(link["path"]).name == "bingux.target"
    }
    for unit_dir in unit_dirs:
        for enabled in unit_dir.glob("*.wants/bingux.target"):
            if enabled.is_symlink() and enabled.resolve() == target_path.resolve():
                enabled.unlink()
    for link in manifest.get("links", []):
        path = Path(link["path"])
        target_path = Path(link["target"])
        if path.is_symlink() and path.resolve() == target_path.resolve():
            path.unlink()
    remove_session_config()
    shutil.rmtree(prefix)
    # bingux-shell unpacks the shell archive here on first start.
    cache = Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache") / "bingux/shell"
    if cache.is_dir():
        shutil.rmtree(cache)
    print(f"Removed Bingux install: {prefix}")
    print("  user configuration was kept")


# The applications-only install: Settings, Files, Calendar, Preview, Media and Taxonomy with what Settings
# needs (the configuration command and the sound effects engine), put below one
# prefix such as ~/.local. It never installs the shell: no Quickshell files, no
# Gnoblin module, no session or user-service changes. A manifest records every
# file, its checksum, the file it displaced and the folders it created, so
# --uninstall removes exactly that and puts the displaced files back.
APPS_PROGRAMS = (
    "bingux-config",
    "bingux-settings",
    "bingux-files",
    "bingux-calculator",
    "bingux-weather",
    "bingux-text-editor",
    "bingux-preview",
    "bingux-calendar",
    "bingux-preview-host",
    "bingux-media",
    "bingux-taxonomy",
    "bingux-effects",
)
APPS_MANIFEST = Path("share/bingux-apps/manifest.json")
APPS_HELPER = Path("share/bingux-apps/install-shell.py")
APPS_BACKUP_SUFFIX = ".pre-bingux-apps.bak"
# Written by the cache tools into folders the install may have created.
APPS_CACHE_FILES = ("mimeinfo.cache", "icon-theme.cache")


def default_apps_prefix():
    return Path.home() / ".local"


def sha256_file(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def apps_payload(source, cargo, prefix):
    """Return (destination, content or source path, mode, strip) for every installed file."""
    bin_dir = str(prefix / "bin")
    entries = []
    for name in APPS_PROGRAMS:
        entries.append((prefix / "bin" / name, cargo / "release" / name, 0o755, True))
    for package, name in (
        ("apps/settings", "bingux-settings"),
        ("apps/files", "bingux-files"),
        ("apps/calculator", "bingux-calculator"),
        ("apps/weather", "bingux-weather"),
        ("apps/text-editor", "bingux-text-editor"),
        ("apps/media", "bingux-media"),
        ("apps/preview", "bingux-preview"),
        ("apps/calendar", "bingux-calendar"),
        ("apps/taxonomy", "bingux-taxonomy"),
    ):
        directory = source / package
        # Exec names the program by its bare name; point it at this install, so
        # the entry works when the launcher's PATH lacks the prefix.
        desktop = re.sub(
            r"^(Exec=)(bingux-[a-z]+)(?=[ \n]|$)",
            lambda match: match.group(1) + bin_dir + "/" + match.group(2),
            (directory / (name + ".desktop")).read_text(),
            flags=re.MULTILINE,
        )
        entries.append((prefix / "share/applications" / (name + ".desktop"), desktop.encode(), 0o644, False))
        entries.append(
            (prefix / "share/icons/hicolor/scalable/apps" / (name + ".svg"), directory / (name + ".svg"), 0o644, False)
        )
    for path, relative in catalogues(source):
        entries.append((prefix / "share/bingux/locale" / relative, path, 0o644, False))
    # No AppStream metainfo: appstreamcli and software centres index only the
    # system metainfo folders, so a copy below ~/.local would never be read.
    for path in sorted((source / "data/man").glob("*.1")):
        entries.append((prefix / "share/man/man1" / path.name, path, 0o644, False))
    # bingux-searchd reads this manifest to know Settings exposes search.
    search_app = (source / "data/search-apps/bingux-settings.json").read_text().replace("@BINDIR@", bin_dir)
    entries.append((prefix / "share/bingux/search-apps/bingux-settings.json", search_app.encode(), 0o644, False))
    # Settings turns the sound effects on by enabling this template unit; the
    # user manager reads $XDG_DATA_HOME/systemd/user. Nothing is enabled here.
    unit = (source / "data/systemd/bingux-effects@.service").read_text().replace("/usr/bin", bin_dir)
    entries.append((prefix / "share/systemd/user/bingux-effects@.service", unit.encode(), 0o644, False))
    # The way out does not need the source checkout.
    entries.append((prefix / APPS_HELPER, Path(__file__).resolve(), 0o755, False))
    uninstall = (
        "#!/bin/sh\nset -eu\nexec "
        + shlex.quote(sys.executable)
        + " "
        + shlex.quote(str(prefix / APPS_HELPER))
        + " --apps --uninstall --prefix "
        + shlex.quote(str(prefix))
        + ' "$@"\n'
    )
    entries.append((prefix / "bin/bingux-apps-uninstall", uninstall.encode(), 0o755, False))
    missing = [str(entry[1]) for entry in entries if isinstance(entry[1], Path) and not entry[1].is_file()]
    if missing:
        raise ValueError("build the programs first (make apps); missing: " + ", ".join(missing))
    return entries


def load_apps_manifest(prefix):
    path = prefix / APPS_MANIFEST
    if not path.is_file():
        return None
    manifest = json.loads(path.read_text())
    if manifest.get("format") != 1 or manifest.get("kind") != "bingux-apps":
        raise ValueError(f"invalid Bingux apps manifest: {path}")
    if Path(manifest.get("prefix", "")).resolve() != prefix.resolve():
        raise ValueError(f"manifest {path} belongs to {manifest.get('prefix')}, not {prefix}")
    return manifest


def refresh_desktop_caches(prefix):
    """Refresh the user-level desktop, icon and MIME caches below prefix/share.

    A cache that does not exist is not created, except the desktop database,
    whose mimeinfo.cache is what makes `gio mime` list the new handlers.
    """
    share = prefix / "share"
    steps = []
    if (share / "applications").is_dir():
        steps.append(["update-desktop-database", "-q", str(share / "applications")])
    icons = share / "icons/hicolor"
    if (icons / "icon-theme.cache").is_file():
        # -t: the user's hicolor folder has no index.theme of its own.
        steps.append(["gtk-update-icon-cache", "-q", "-f", "-t", str(icons)])
    if (share / "mime").is_dir():
        steps.append(["update-mime-database", str(share / "mime")])
    for command in steps:
        if shutil.which(command[0]) is None:
            print(f"  cache: {command[0]} is not installed; skipped", file=sys.stderr)
            continue
        result = subprocess.run(command, capture_output=True, text=True)
        if result.returncode != 0:
            print(f"  cache: {' '.join(command)} failed: {result.stderr.strip()}", file=sys.stderr)
        else:
            print("  cache: " + " ".join(command))


def install_apps(source, prefix, cargo, strip=True, update_caches=True):
    previous = load_apps_manifest(prefix)
    owned = {prefix / entry["path"] for entry in previous["files"]} if previous else set()
    # A file displaced by an earlier run stays displaced by it.
    former_backups = {entry["path"]: entry["backup"] for entry in previous["files"]} if previous else {}
    plan = apps_payload(source, cargo, prefix)
    strip_tool = shutil.which("strip") if strip else None
    if strip and strip_tool is None:
        raise ValueError("strip is not installed (binutils); pass --no-strip to install the programs as built")
    backups = {}
    for destination, _content, _mode, _strip in plan:
        if destination in owned or not os.path.lexists(destination):
            continue
        backup = destination.with_name(destination.name + APPS_BACKUP_SUFFIX)
        if os.path.lexists(backup):
            raise ValueError(f"{destination} exists and so does its backup {backup}; move one away first")
        backups[destination] = backup
    created_dirs = [Path(directory) for directory in previous["dirs"]] if previous else []
    written = []
    moved = []
    entries = []
    try:
        for destination, backup in backups.items():
            os.rename(destination, backup)
            moved.append((destination, backup))
            print(f"  kept the existing {destination} as {backup.name}")
        for destination, content, mode, strippable in plan:
            missing = []
            parent = destination.parent
            while not parent.exists():
                missing.append(parent)
                parent = parent.parent
            for directory in reversed(missing):
                directory.mkdir()
                created_dirs.append(directory)
            temporary = destination.with_name(f".{destination.name}.tmp-{os.getpid()}")
            if isinstance(content, Path):
                shutil.copyfile(content, temporary)
            else:
                temporary.write_bytes(content)
            temporary.chmod(mode)
            if strippable and strip_tool:
                subprocess.run([strip_tool, "--strip-unneeded", str(temporary)], check=True)
            if destination not in owned:
                written.append(destination)
            os.replace(temporary, destination)
            relative = str(destination.relative_to(prefix))
            entries.append(
                {
                    "path": relative,
                    "sha256": sha256_file(destination),
                    "backup": (
                        str(backups[destination].relative_to(prefix))
                        if destination in backups
                        else former_backups.get(relative)
                    ),
                }
            )
        # Files a former install owned that this one no longer ships.
        shipped = {destination for destination, *_ in plan}
        for entry in previous["files"] if previous else []:
            path = prefix / entry["path"]
            if path not in shipped and path.is_file() and sha256_file(path) == entry["sha256"]:
                path.unlink()
        manifest = {
            "format": 1,
            "kind": "bingux-apps",
            "prefix": str(prefix),
            "files": entries,
            "dirs": [str(directory) for directory in created_dirs],
        }
        (prefix / APPS_MANIFEST).write_text(json.dumps(manifest, indent=2) + "\n")
    except BaseException:
        for path in written:
            path.unlink(missing_ok=True)
        for destination, backup in reversed(moved):
            os.rename(backup, destination)
        for directory in reversed(created_dirs):
            try:
                directory.rmdir()
            except OSError:
                pass
        raise
    print(f"Installed the Bingux apps under {prefix}")
    for name in (
        "bingux-settings",
        "bingux-files",
        "bingux-text-editor",
        "bingux-weather",
        "bingux-calculator",
        "bingux-media",
        "bingux-preview",
        "bingux-calendar",
        "bingux-taxonomy",
    ):
        print(f"  {prefix / 'bin' / name}")
    if update_caches:
        refresh_desktop_caches(prefix)
    print("  no defaults were changed; to make Files the default folder handler run:")
    print("    xdg-mime default bingux-files.desktop inode/directory")
    print(f"  remove with: {prefix / 'bin/bingux-apps-uninstall'}")


def uninstall_apps(prefix, update_caches=True):
    manifest = load_apps_manifest(prefix)
    if manifest is None:
        raise ValueError(f"{prefix} has no Bingux apps install ({APPS_MANIFEST} is missing)")
    removed = 0
    for entry in reversed(manifest["files"]):
        path = prefix / entry["path"]
        if os.path.lexists(path):
            if path.is_symlink() or not path.is_file() or sha256_file(path) != entry["sha256"]:
                print(f"  kept {path}: it changed after the install", file=sys.stderr)
                continue
            path.unlink()
            removed += 1
        if entry["backup"]:
            backup = prefix / entry["backup"]
            if os.path.lexists(backup):
                if os.path.lexists(path):
                    print(f"  left {backup} in place: {path} exists", file=sys.stderr)
                else:
                    os.rename(backup, path)
                    print(f"  restored {path}")
    (prefix / APPS_MANIFEST).unlink()
    if update_caches:
        refresh_desktop_caches(prefix)
    for directory in map(Path, reversed(manifest["dirs"])):
        if directory.is_dir():
            for cache in APPS_CACHE_FILES:
                if [child.name for child in directory.iterdir()] == [cache]:
                    (directory / cache).unlink()
            try:
                directory.rmdir()
            except OSError:
                pass
    print(f"Removed the Bingux apps from {prefix} ({removed} files)")
    print("  user configuration, Files settings and sound effect presets were kept")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--user", action="store_true", help="manage a self-contained user install")
    parser.add_argument(
        "--apps",
        action="store_true",
        help="install only Settings, Files and Taxonomy (no shell) below --prefix (default ~/.local)",
    )
    parser.add_argument("--uninstall", action="store_true", help="remove a managed user or apps install")
    parser.add_argument("--no-strip", action="store_true", help="with --apps: install the programs unstripped")
    parser.add_argument("--prefix")
    parser.add_argument("--destdir", default="")
    parser.add_argument("--build-dir", default="build")
    parser.add_argument("--qml-dir")
    parser.add_argument("--cargo-dir", help="Cargo target directory that holds release/ (default: BUILD_DIR/cargo)")
    parser.add_argument("--no-systemd", action="store_true", help="do not reload or start user services")
    parser.add_argument(
        "--os-image",
        action="store_true",
        help="also install the login screen of Bingux OS (greeter programs, greetd, polkit and tmpfiles files); system installs only",
    )
    parser.add_argument(
        "--no-cache-update",
        action="store_true",
        help="with --apps: do not refresh the desktop, icon and MIME caches",
    )
    args = parser.parse_args()
    if args.apps:
        if args.user or args.destdir or args.qml_dir or args.os_image:
            parser.error("--apps cannot be combined with --user, --destdir, --qml-dir or --os-image")
        prefix = Path(args.prefix or default_apps_prefix()).expanduser()
        validate_prefix(parser, prefix)
        try:
            if args.uninstall:
                uninstall_apps(prefix, not args.no_cache_update)
            else:
                source = Path(__file__).resolve().parents[1]
                cargo = Path(args.cargo_dir).resolve() if args.cargo_dir else Path(args.build_dir).resolve() / "cargo"
                install_apps(source, prefix, cargo, not args.no_strip, not args.no_cache_update)
        except (KeyError, OSError, TypeError, ValueError, json.JSONDecodeError, subprocess.CalledProcessError) as error:
            parser.error(str(error))
        return
    if args.os_image and (args.user or args.uninstall):
        parser.error("--os-image is only valid for a system install")
    if args.no_strip or args.no_cache_update:
        parser.error("--no-strip and --no-cache-update are only valid with --apps")
    if args.uninstall and not args.user:
        parser.error("--uninstall is only valid with --user or --apps")
    if args.user and args.destdir:
        parser.error("--destdir cannot be used with --user")
    if args.user and args.prefix is None:
        args.prefix = str(default_user_prefix())
    if args.prefix is None:
        args.prefix = "/usr/local"
    prefix = Path(args.prefix).expanduser()
    validate_prefix(parser, prefix)
    qml = Path(args.qml_dir or prefix / "lib/bingux/qml")
    if not qml.is_absolute():
        parser.error("prefix and QML directory must be absolute")
    if args.user:
        try:
            qml.relative_to(prefix)
        except ValueError:
            parser.error("--qml-dir must be inside --prefix for a managed user install")
    if args.uninstall:
        try:
            uninstall_user(prefix, args.no_systemd)
        except (KeyError, OSError, TypeError, ValueError, json.JSONDecodeError) as error:
            parser.error(str(error))
        return
    source = Path(__file__).resolve().parents[1]
    build = Path(args.build_dir).resolve()
    cargo = Path(args.cargo_dir).resolve() if args.cargo_dir else None
    try:
        if args.user:
            install_user(source, build, prefix, qml, args.no_systemd, cargo)
            return
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.error(str(error))
    stage = Path(args.destdir or "/").resolve()

    def target(path):
        return stage / path.relative_to("/")

    try:
        build_payload(source, build, prefix, qml, target, cargo=cargo, os_image=args.os_image)
    except (OSError, ValueError) as error:
        parser.error(str(error))
    print("Installed Bingux under " + str(target(prefix)))


if __name__ == "__main__":
    main()
