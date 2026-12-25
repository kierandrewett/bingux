#!/usr/bin/env python3
"""Check staged installation paths without installing into the host."""

from pathlib import Path
import importlib.util
import json
import os
import re
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]

# The installer's own tables, so a plugin added to one place and not to the others fails here.
_spec = importlib.util.spec_from_file_location("install_shell", ROOT / "scripts/install-shell.py")
install_shell = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(install_shell)
SHELL_PLUGINS = install_shell.SHELL_PLUGINS
# The plugins of gnoblin/bingux.kdl: the others run in a session of their own and have their block there.
DESKTOP_PLUGINS = tuple(name for name in SHELL_PLUGINS if name not in install_shell.OWN_SESSION_PLUGINS)


def library_name(plugin):
    return "libbingux_shell_" + plugin.replace("-", "_") + ".so"


def block_name(plugin):
    """The name of a plugin's block in config.kdl, which is the plugin's name to Gnoblin. `notifications`, `capture` and `window-frames`
    are the names of Gnoblin's own sections, so the plugins of those names are `bingux-notifications`, `bingux-capture` and
    `bingux-window-frames`."""
    return {
        "notifications": "bingux-notifications",
        "capture": "bingux-capture",
        "window-frames": "bingux-window-frames",
    }.get(plugin, plugin)


# Every build output the installer copies, as placeholder files.
BUILD_OUTPUTS = (
    "text/libbinguxtext.so",
    "effects/libbinguxeffects.so",
    "wayland-sync/libbinguxwaylandsync.so",
    "bingux-audio-meter",
    "bingux-image-clipboard",
    "bingux-shell/quickshell/src/bingux-shell",
    "bingux-shell.sxa",
    "cargo/release/bingux-shell-client",
    "cargo/release/bingux-searchd",
    "cargo/release/bingux-statusd",
    "cargo/release/bingux-session",
    "cargo/release/bingux-lock",
    "cargo/release/bingux-bsm-greeter",
    "cargo/release/bingux-config",
    "cargo/release/bingux-helper",
    "cargo/release/bingux-settings",
    "cargo/release/bingux-files",
    "cargo/release/bingux-calculator",
    "cargo/release/bingux-calendar",
    "cargo/release/bingux-media",
    "cargo/release/bingux-text-editor",
    "cargo/release/bingux-weather",
    "cargo/release/bingux-preview",
    "cargo/release/bingux-taxonomy",
    "cargo/release/bingux-preview-host",
    "cargo/release/bingux-effects",
    *("cargo/release/" + library_name(name) for name in SHELL_PLUGINS),
    "cargo/release/xdg-desktop-portal-bingux",
    "cargo/release/bingux-global-shortcuts",
)


# What only the Bingux OS image installs (--os-image): the login screen and its system files.
OS_IMAGE_FILES = (
    "usr/bin/bingux-greeter-session",
    "usr/bin/bingux-bsm-greeter",
    "usr/libexec/bingux/bingux-bsm-greeter",
    "usr/share/bingux/greeter/gnoblin.kdl",
    "usr/share/bingux/greeter/greetd.toml",
    "usr/share/polkit-1/rules.d/50-bingux-greeter.rules",
    "usr/lib/tmpfiles.d/bingux-greeter.conf",
    "usr/lib/systemd/user/bingux-greeter-export.service",
    "usr/lib/systemd/user/bingux-greeter-export.path",
    "usr/lib/systemd/user/bingux-bsm-publish.service",
    "usr/lib/systemd/user/bingux-bsm-publish.path",
    "usr/lib/systemd/user/bingux.target.d/10-bingux-os.conf",
)


def write_build_fixtures(build):
    for filename in BUILD_OUTPUTS:
        path = build / filename
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("test fixture\n")


class InstallTest(unittest.TestCase):
    def check_session_file(self, kdl, plugin_dir, bin_dir, libexec_dir):
        """What every copy of gnoblin/bingux.kdl holds, with the paths of its install written in."""
        blocks = dict(re.findall(r"^([a-z][a-z0-9-]*) \{\n(.*?)^\}", kdl, re.M | re.S))
        for name in DESKTOP_PLUGINS:
            self.assertIn(block_name(name), blocks, f"the plugin {name} has no block")
            self.assertIn(f'    path "{plugin_dir}/{library_name(name)}"\n', blocks[block_name(name)])
        # A block with a `path` is a plugin that ships: no other one, and none twice.
        self.assertEqual(
            sorted(name for name, body in blocks.items() if "    path " in body),
            sorted(block_name(name) for name in DESKTOP_PLUGINS),
        )
        # The plugins that start a Bingux program say the prefix they are installed under (the plugin cannot learn it itself).
        prefix = bin_dir.removesuffix("/bin")
        starting = (
            "wallpaper",
            "top-bar",
            "control-centre",
            "dock",
            "switcher",
            "bingux-capture",
            "emoji",
            "window-tools",
            "search",
        )
        self.assertEqual(
            sorted(name for name, body in blocks.items() if "    prefix " in body),
            sorted(starting),
            "which blocks name a prefix",
        )
        for name in starting:
            self.assertIn(f'    prefix "{prefix}"\n', blocks[name])
        openers = re.findall(r"^([a-z][a-z0-9-]*) \{$", kdl, re.M)
        self.assertEqual(len(openers), len(set(openers)), "a block is written twice")
        # The bundled plugins a Bingux surface replaces are off, each with the reason beside it.
        for name in ("window-switcher", "window-menu", "alerts", "notification-toasts", "overview", "launcher"):
            self.assertRegex(kdl, rf"(?m)^{name} false // \S", f"{name} is not switched off with a reason")
        # The programs that stay programs are started from the installed paths.
        self.assertIn(f"exec {bin_dir}/bingux-statusd", kdl)
        self.assertIn(f"exec {libexec_dir}/search-service", kdl)
        if plugin_dir != "/usr/lib/bingux/plugins":
            self.assertNotIn("/usr/lib/bingux/plugins", kdl)
        if bin_dir != "/usr/bin":
            self.assertNotIn("/usr/bin/", kdl)
        if libexec_dir != "/usr/libexec/bingux":
            self.assertNotIn("/usr/libexec/bingux", kdl)

    def test_user_upgrade_migrates_legacy_launcher_without_losing_search_settings(self):
        with tempfile.TemporaryDirectory() as name:
            base = Path(name)
            build, prefix = base / "build", base / "install"
            home, config = base / "home", base / "config"
            write_build_fixtures(build)
            search_config = config / "bingux/search.json"
            search_config.parent.mkdir(parents=True)
            search_config.write_text(
                json.dumps(
                    {
                        "protocolVersion": 1,
                        "providerManifestPaths": ["/custom/provider.json"],
                        "commands": {
                            "applicationLauncher": ["/usr/bin/gtk-launch"],
                            "fileOpener": ["/custom/open"],
                            "clipboard": ["/custom/copy"],
                        },
                    }
                )
                + "\n"
            )
            environment = {
                **os.environ,
                "HOME": str(home),
                "XDG_CONFIG_HOME": str(config),
            }
            subprocess.run(
                [
                    "python3",
                    str(ROOT / "scripts/install-shell.py"),
                    "--user",
                    "--no-systemd",
                    "--prefix",
                    str(prefix),
                    "--build-dir",
                    str(build),
                ],
                env=environment,
                check=True,
            )
            migrated = json.loads(search_config.read_text())
            self.assertEqual(
                migrated["commands"]["applicationLauncher"],
                [
                    sys.executable,
                    str(prefix / "libexec/bingux/shell/launch-application.py"),
                ],
            )
            self.assertEqual(migrated["commands"]["fileOpener"], ["/custom/open"])
            self.assertEqual(migrated["commands"]["clipboard"], ["/custom/copy"])
            self.assertEqual(migrated["providerManifestPaths"], ["/custom/provider.json"])
            migrated["commands"]["applicationLauncher"] = ["/custom/launch"]
            search_config.write_text(json.dumps(migrated) + "\n")
            subprocess.run(
                [
                    "python3",
                    str(ROOT / "scripts/install-shell.py"),
                    "--user",
                    "--no-systemd",
                    "--prefix",
                    str(prefix),
                    "--build-dir",
                    str(build),
                ],
                env=environment,
                check=True,
            )
            self.assertEqual(
                json.loads(search_config.read_text())["commands"]["applicationLauncher"],
                ["/custom/launch"],
            )

    def test_stage(self):
        with tempfile.TemporaryDirectory() as name:
            base = Path(name)
            build, stage = base / "build", base / "stage"
            write_build_fixtures(build)
            subprocess.run(
                [
                    "python3",
                    str(ROOT / "scripts/install-shell.py"),
                    "--prefix",
                    "/usr",
                    "--destdir",
                    str(stage),
                    "--build-dir",
                    str(build),
                ],
                check=True,
            )
            for name in ("binguxctl",):
                launcher = stage / "usr/bin" / name
                self.assertTrue(launcher.stat().st_mode & 0o111)
                subprocess.run(["sh", "-n", str(launcher)], check=True)
                self.assertNotIn(str(stage), launcher.read_text())
            # The shell surfaces are one binary; the names select the mode.
            self.assertTrue((stage / "usr/bin/bingux-shell").stat().st_mode & 0o111)
            for name in (
                "bingux",
                "bingux-popouts",
            ):
                link = stage / "usr/bin" / name
                self.assertTrue(link.is_symlink())
                self.assertEqual(os.readlink(link), "bingux-shell")
            # The lock screen is a program of its own (shell/lock), copied from the Cargo build: not a name of
            # bingux-shell, which would start the Quickshell lock that no longer exists.
            lock = stage / "usr/bin/bingux-lock"
            self.assertFalse(lock.is_symlink())
            self.assertTrue(lock.stat().st_mode & 0o111)
            self.assertEqual(lock.read_bytes(), (build / "cargo/release/bingux-lock").read_bytes())
            launcher = (stage / "usr/bin/binguxctl").read_text()
            self.assertIn("libexec/bingux/binguxctl.py", launcher)
            self.assertNotIn("QUICKSHELL", launcher)
            config = json.loads((stage / "usr/share/bingux/search.json").read_text())
            self.assertEqual(config["commands"]["applicationLauncher"][0], sys.executable)
            self.assertEqual(
                config["commands"]["applicationLauncher"][1],
                "/usr/libexec/bingux/shell/launch-application.py",
            )
            self.assertEqual(config["commands"]["fileOpener"], ["/usr/bin/xdg-open"])
            self.assertEqual(config["commands"]["clipboard"], ["/usr/bin/wl-copy"])
            search_service = stage / "usr/libexec/bingux/search-service"
            subprocess.run(["sh", "-n", str(search_service)], check=True)
            # The command points at the installed path, never the staging root.
            self.assertIn(
                "exec /usr/libexec/bingux/search-service",
                (stage / "usr/bin/bingux-search-service").read_text(),
            )
            self.assertIn(
                "/usr/libexec/bingux/shell/migrate-search-config.py",
                search_service.read_text(),
            )
            # QML and assets ship in the archive beside the QML plugins, not as loose files.
            self.assertTrue((stage / "usr/lib/bingux/bingux-shell.sxa").is_file())
            self.assertFalse((stage / "usr/share/bingux/shell").exists())
            self.assertTrue((stage / "usr/libexec/bingux/shell/bingux_runtime.py").is_file())
            # The shell's icons ship in the archive; no theme is installed beside it.
            self.assertFalse((stage / "usr/share/bingux/icons").exists())
            self.assertFalse((stage / "usr/share/icons/Adwaita").exists())
            self.assertFalse((stage / "usr/share/gnoblin/conf.d/bingux.lua").exists())
            # Two lock screens would both draw: the session's config.kdl turns Gnoblin's own off.
            kdl = (stage / "usr/share/gnoblin/conf.d/bingux.kdl").read_text()
            self.assertIn("\nlock-screen false\n", kdl)
            self.check_session_file(kdl, "/usr/lib/bingux/plugins", "/usr/bin", "/usr/libexec/bingux")
            for name in SHELL_PLUGINS:
                library = stage / "usr/lib/bingux/plugins" / library_name(name)
                self.assertTrue(library.stat().st_mode & 0o111, library)
                self.assertEqual(library.read_bytes(), (build / "cargo/release" / library_name(name)).read_bytes())
            self.assertTrue((stage / "usr/lib/bingux/qml/Bingux/Text/qmldir").is_file())
            self.assertTrue((stage / "usr/lib/bingux/qml/Bingux/Effects/libbinguxeffects.so").is_file())
            self.assertTrue((stage / "usr/lib/bingux/qml/Bingux/Wayland/libbinguxwaylandsync.so").is_file())
            self.assertFalse((stage / "home").exists())
            self.assertFalse((stage / "usr/libexec/bingux/shell/__pycache__").exists())
            unit = (stage / "usr/lib/systemd/user/bingux.service").read_text()
            self.assertIn("LimitCORE=0", unit)
            self.assertIn("ExecStart=/usr/bin/bingux --no-color", unit)
            search_unit = (stage / "usr/lib/systemd/user/bingux-search-ui.service").read_text()
            switcher_unit = (stage / "usr/lib/systemd/user/bingux-switcher-ui.service").read_text()
            self.assertIn("ExecStart=/usr/bin/bingux-search-ui", search_unit)
            self.assertIn("ExecStart=/usr/bin/bingux-switcher-ui", switcher_unit)
            lock_unit = (stage / "usr/lib/systemd/user/bingux-lock.service").read_text()
            self.assertIn("ExecStart=/usr/bin/bingux-lock", lock_unit)
            self.assertNotIn("WantedBy=", lock_unit)
            searchd_unit = (stage / "usr/lib/systemd/user/bingux-searchd.service").read_text()
            self.assertIn("ExecStart=/usr/libexec/bingux/search-service", searchd_unit)
            target_unit = (stage / "usr/lib/systemd/user/bingux.target").read_text()
            self.assertIn("WantedBy=gnoblin-session.target", target_unit)
            self.assertNotIn("gnome-session@gnoblin.target", target_unit)
            self.assertNotIn("WantedBy=graphical-session.target", target_unit)
            # Only the helper daemons are pulled in. The shell's surfaces are Gnoblin plugins that config.kdl
            # enables, so wanting them here would start a second copy.
            wants = next(line for line in target_unit.splitlines() if line.startswith("Wants="))
            self.assertEqual(
                set(wants[len("Wants=") :].split()),
                {
                    "bingux-searchd.service",
                    "bingux-statusd.service",
                    "xdg-desktop-portal-bingux.service",
                    "bingux-global-shortcuts.service",
                },
            )
            # Nothing of the Bingux OS login screen is installed without --os-image.
            for path in OS_IMAGE_FILES:
                self.assertFalse((stage / path).exists(), path)
            self.assertFalse((stage / "usr/lib/systemd/user/bingux.target.d").exists())
            portal_unit = (stage / "usr/lib/systemd/user/xdg-desktop-portal-bingux.service").read_text()
            self.assertIn("ExecStart=/usr/libexec/bingux/xdg-desktop-portal-bingux", portal_unit)
            self.assertIn("Environment=BINGUXCTL=/usr/bin/binguxctl", portal_unit)
            portal_dbus = stage / "usr/share/dbus-1/services/org.freedesktop.impl.portal.desktop.bingux.service"
            self.assertIn(
                "Exec=/usr/libexec/bingux/xdg-desktop-portal-bingux",
                portal_dbus.read_text(),
            )

            # The files each package takes: applications, sound effects, metadata.
            for path in (
                "usr/bin/bingux-settings",
                "usr/bin/bingux-files",
                "usr/bin/bingux-calculator",
                "usr/bin/bingux-preview",
                "usr/bin/bingux-taxonomy",
                "usr/bin/bingux-preview-host",
                "usr/bin/bingux-effects",
                "usr/bin/bingux-config",
                "usr/lib/systemd/user/bingux-effects@.service",
                "usr/lib/systemd/user-preset/90-bingux.preset",
                "usr/share/man/man1/bingux-settings.1",
                "usr/share/man/man1/bingux-files.1",
                "usr/share/man/man1/bingux-calculator.1",
                "usr/share/man/man1/bingux-preview.1",
                "usr/share/man/man1/bingux-config.1",
                "usr/share/man/man1/bingux-effects.1",
                "usr/share/man/man1/bingux-taxonomy.1",
                "usr/share/metainfo/dev.drewett.bingux.Settings.metainfo.xml",
                "usr/share/metainfo/dev.drewett.bingux.Files.metainfo.xml",
                "usr/share/metainfo/dev.drewett.bingux.Preview.metainfo.xml",
                "usr/share/metainfo/dev.drewett.bingux.Taxonomy.metainfo.xml",
                "usr/share/applications/bingux-files.desktop",
                "usr/share/icons/hicolor/scalable/apps/bingux-files.svg",
            ):
                self.assertTrue((stage / path).is_file(), path)
            self.assertFalse((stage / "usr/lib/ladspa").exists(), "no plugin of Bingux's own is installed")
            effects_unit = (stage / "usr/lib/systemd/user/bingux-effects@.service").read_text()
            self.assertIn("ExecStart=/usr/bin/bingux-effects run %i", effects_unit)
            self.assertIn(
                "enable bingux.target",
                (stage / "usr/lib/systemd/user-preset/90-bingux.preset").read_text(),
            )
            # The shell draws only Bingux icons: no copy of the Adwaita theme is installed,
            # and the licence of the Bingux icons sits beside the other licences.
            self.assertFalse((stage / "usr/share/bingux/icons").exists())
            self.assertFalse((stage / "usr/share/icons/Adwaita").exists())
            self.assertTrue((stage / "usr/share/licenses/bingux/icons/COPYING").is_file())
            self.assertFalse((stage / "usr/share/licenses/adwaita-icon-theme").exists())
            self.assertFalse((stage / "usr/share/licenses/bingux/adwaita-icon-theme").exists())
            manifest = json.loads((stage / "usr/share/bingux/search-apps/bingux-settings.json").read_text())
            self.assertEqual(manifest["command"], ["/usr/bin/bingux-settings"])
            # A package builder stages below a build root; no installed file may name it
            # (rpm's check-buildroot rejects the build when one does).
            for path in stage.rglob("*"):
                if path.is_file() and not path.is_symlink():
                    self.assertNotIn(str(stage).encode(), path.read_bytes(), str(path))

    def test_os_image_adds_the_login_screen(self):
        with tempfile.TemporaryDirectory() as name:
            base = Path(name)
            build, stage = base / "build", base / "stage"
            write_build_fixtures(build)
            subprocess.run(
                [
                    "python3",
                    str(ROOT / "scripts/install-shell.py"),
                    "--os-image",
                    "--prefix",
                    "/usr",
                    "--destdir",
                    str(stage),
                    "--build-dir",
                    str(build),
                ],
                check=True,
            )
            for path in OS_IMAGE_FILES:
                self.assertTrue((stage / path).exists(), path)
            dropin = (stage / "usr/lib/systemd/user/bingux.target.d/10-bingux-os.conf").read_text()
            self.assertIn("Wants=bingux-greeter-export.service bingux-greeter-export.path", dropin)
            # The greeter account has no profile: its scripts name the install's own programs.
            greeter = (stage / "usr/bin/bingux-greeter-session").read_text()
            self.assertIn("/usr/share/bingux/greeter/gnoblin.kdl", greeter)
            self.assertNotIn(str(stage), greeter)

    def test_os_image_writes_the_install_prefix_into_the_greeter_session_file(self):
        with tempfile.TemporaryDirectory() as name:
            base = Path(name)
            build, stage = base / "build", base / "stage"
            write_build_fixtures(build)
            subprocess.run(
                [
                    "python3",
                    str(ROOT / "scripts/install-shell.py"),
                    "--os-image",
                    "--prefix",
                    "/opt/bingux",
                    "--destdir",
                    str(stage),
                    "--build-dir",
                    str(build),
                ],
                check=True,
            )
            (found,) = stage.rglob("greeter/gnoblin.kdl")
            kdl = found.read_text()
            self.assertNotIn("/usr/lib/bingux/plugins", kdl)
            self.assertNotIn("/usr/local/bin/", kdl)
            self.assertNotIn('prefix "/usr"', kdl)
            self.assertEqual(
                len(re.findall(r'(?m)^\s+prefix "/opt/bingux"$', kdl)), 2, "the bar and the Control Centre"
            )
            self.assertIn('session-program "/opt/bingux/bin/bingux-session"', kdl)
            self.assertIn('command "/opt/bingux/bin/bingux-statusd"', kdl)
            self.assertNotRegex(kdl, r"(?m)^\s+socket ", "the socket is greetd's own, from $GREETD_SOCK")
            libraries = re.findall(r'(?m)^\s+path "([^"]+)"$', kdl)
            self.assertEqual(len(libraries), 3, libraries)
            for library in libraries:
                self.assertTrue((stage / library.lstrip("/")).is_file(), f"{library} is not installed")

    def test_os_image_is_refused_for_a_user_install(self):
        with tempfile.TemporaryDirectory() as name:
            result = subprocess.run(
                [
                    "python3",
                    str(ROOT / "scripts/install-shell.py"),
                    "--user",
                    "--os-image",
                    "--prefix",
                    str(Path(name) / "p"),
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("--os-image", result.stderr)

    def test_portal_service_follows_a_non_usr_prefix(self):
        with tempfile.TemporaryDirectory() as name:
            base = Path(name)
            build, stage = base / "build", base / "stage"
            write_build_fixtures(build)
            subprocess.run(
                [
                    "python3",
                    str(ROOT / "scripts/install-shell.py"),
                    "--prefix",
                    "/opt/bingux",
                    "--destdir",
                    str(stage),
                    "--build-dir",
                    str(build),
                ],
                check=True,
            )
            prefix = stage / "opt/bingux"
            dbus = (prefix / "share/dbus-1/services/org.freedesktop.impl.portal.desktop.bingux.service").read_text()
            self.assertIn("Exec=/opt/bingux/libexec/bingux/xdg-desktop-portal-bingux", dbus)
            self.assertNotIn("/usr/libexec", dbus)
            unit = (prefix / "lib/systemd/user/xdg-desktop-portal-bingux.service").read_text()
            self.assertIn("ExecStart=/opt/bingux/libexec/bingux/xdg-desktop-portal-bingux", unit)
            self.assertIn("Environment=BINGUXCTL=/opt/bingux/bin/binguxctl", unit)
            # The session file names this prefix's plugin libraries and programs, not /usr.
            self.check_session_file(
                (prefix / "share/gnoblin/conf.d/bingux.kdl").read_text(),
                "/opt/bingux/lib/bingux/plugins",
                "/opt/bingux/bin",
                "/opt/bingux/libexec/bingux",
            )

    def test_missing_build_fails_before_install(self):
        with tempfile.TemporaryDirectory() as name:
            stage = Path(name) / "stage"
            result = subprocess.run(
                [
                    "python3",
                    str(ROOT / "scripts/install-shell.py"),
                    "--destdir",
                    str(stage),
                    "--build-dir",
                    name,
                ],
                capture_output=True,
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertFalse(stage.exists())

    def test_user_install_is_central_and_removable(self):
        with tempfile.TemporaryDirectory() as name:
            base = Path(name)
            build, prefix = base / "build", base / "install"
            home, config = base / "home", base / "config"
            write_build_fixtures(build)
            environment = {
                **os.environ,
                "HOME": str(home),
                "XDG_CONFIG_HOME": str(config),
            }
            subprocess.run(
                [
                    "python3",
                    str(ROOT / "scripts/install-shell.py"),
                    "--user",
                    "--no-systemd",
                    "--prefix",
                    str(prefix),
                    "--build-dir",
                    str(build),
                ],
                env=environment,
                check=True,
            )
            self.assertTrue((prefix / ".bingux-install.json").is_file())
            self.assertTrue((prefix / "lib/bingux/bingux-shell.sxa").is_file())
            self.assertTrue((prefix / "share/gnoblin/conf.d/bingux.kdl").is_file())
            self.assertFalse((prefix / "share/gnoblin/conf.d/bingux.lua").exists())
            self.check_session_file(
                (prefix / "share/gnoblin/conf.d/bingux.kdl").read_text(),
                f"{prefix}/lib/bingux/plugins",
                f"{prefix}/bin",
                f"{prefix}/libexec/bingux",
            )
            for name in SHELL_PLUGINS:
                self.assertTrue((prefix / "lib/bingux/plugins" / library_name(name)).stat().st_mode & 0o111)
            # Gnoblin is configured by config.kdl alone: no Lua file or loader is written.
            created = config / "gnoblin/config.kdl"
            dropin = config / "gnoblin/conf.d/bingux.kdl"
            self.assertEqual(
                created.read_text(), install_shell.GNOBLIN_INCLUDE_COMMENT + "\n" + install_shell.GNOBLIN_INCLUDE + "\n"
            )
            self.assertFalse((config / "gnoblin/init.lua").exists())
            self.assertFalse((config / "gnoblin/conf.d/bingux.lua").exists())
            self.assertTrue(dropin.is_symlink())
            self.assertEqual(dropin.resolve(), (prefix / "share/gnoblin/conf.d/bingux.kdl").resolve())
            launcher = home / ".local/bin/bingux"
            self.assertTrue(launcher.is_symlink())
            self.assertEqual(launcher.resolve(), (prefix / "bin/bingux").resolve())
            self.assertTrue((home / ".local/bin/bingux-uninstall").is_symlink())
            unit = config / "systemd/user/bingux.service"
            self.assertTrue(unit.is_symlink())
            self.assertIn(f"ExecStart={prefix}/bin/bingux --no-color", unit.read_text())

            subprocess.run(
                [
                    "python3",
                    str(ROOT / "scripts/install-shell.py"),
                    "--user",
                    "--uninstall",
                    "--no-systemd",
                    "--prefix",
                    str(prefix),
                ],
                env=environment,
                check=True,
            )
            self.assertFalse(prefix.exists())
            self.assertFalse(launcher.exists())
            self.assertFalse((home / ".local/bin/bingux-uninstall").exists())
            self.assertFalse(unit.exists())
            self.assertFalse((config / "bingux").exists())
            self.assertFalse(dropin.exists())
            self.assertFalse(created.exists())

    def install(self, prefix, environment, *arguments):
        subprocess.run(
            [
                "python3",
                str(ROOT / "scripts/install-shell.py"),
                "--user",
                "--no-systemd",
                "--prefix",
                str(prefix),
                *arguments,
            ],
            env=environment,
            check=True,
            capture_output=True,
        )

    def uninstall(self, prefix, environment):
        subprocess.run(
            [
                "python3",
                str(ROOT / "scripts/install-shell.py"),
                "--user",
                "--uninstall",
                "--no-systemd",
                "--prefix",
                str(prefix),
            ],
            env=environment,
            check=True,
            capture_output=True,
        )

    def test_install_writes_the_include_once_and_keeps_the_users_config(self):
        with tempfile.TemporaryDirectory() as name:
            base = Path(name)
            build, prefix = base / "build", base / "install"
            home, config = base / "home", base / "config"
            write_build_fixtures(build)
            environment = {**os.environ, "HOME": str(home), "XDG_CONFIG_HOME": str(config)}
            path = config / "gnoblin/config.kdl"
            path.parent.mkdir(parents=True)
            own = '// mine\nwindow-state {\n    focus-mode "hover"\n}\nlauncher true\n'
            path.write_text(own)
            line = install_shell.GNOBLIN_INCLUDE
            for _ in range(2):
                self.install(prefix, environment, "--build-dir", str(build))
                text = path.read_text()
                # The include stands first, so what follows it (the user's own settings) wins; it is there once.
                self.assertEqual(text.count(line), 1)
                self.assertEqual(text, install_shell.GNOBLIN_INCLUDE_COMMENT + "\n" + line + "\n\n" + own)
            self.uninstall(prefix, environment)
            self.assertEqual(path.read_text(), own)

    def test_a_users_own_include_is_not_repeated_or_removed(self):
        with tempfile.TemporaryDirectory() as name:
            base = Path(name)
            build, prefix = base / "build", base / "install"
            home, config = base / "home", base / "config"
            write_build_fixtures(build)
            environment = {**os.environ, "HOME": str(home), "XDG_CONFIG_HOME": str(config)}
            path = config / "gnoblin/config.kdl"
            path.parent.mkdir(parents=True)
            own = 'window-state {\n    focus-mode "hover"\n}\n' + install_shell.GNOBLIN_INCLUDE + "\nlauncher true\n"
            path.write_text(own)
            self.install(prefix, environment, "--build-dir", str(build))
            self.assertEqual(path.read_text(), own)
            self.uninstall(prefix, environment)
            self.assertEqual(path.read_text(), own)

    def test_an_upgrade_removes_the_links_the_older_install_made_and_this_one_does_not(self):
        with tempfile.TemporaryDirectory() as name:
            base = Path(name)
            build, prefix = base / "build", base / "install"
            home, config = base / "home", base / "config"
            write_build_fixtures(build)
            environment = {**os.environ, "HOME": str(home), "XDG_CONFIG_HOME": str(config)}
            self.install(prefix, environment, "--build-dir", str(build))
            # A link in conf.d that an earlier install made, recorded in its manifest, and a drop-in of the user's own.
            old_target = prefix / "share/gnoblin/conf.d/old-integration"
            old_link = config / "gnoblin/conf.d/old-integration"
            old_link.symlink_to(old_target)
            manifest_path = prefix / ".bingux-install.json"
            manifest = json.loads(manifest_path.read_text())
            manifest["links"].append({"path": str(old_link), "target": str(old_target)})
            manifest_path.write_text(json.dumps(manifest))
            other = config / "gnoblin/conf.d/mine.kdl"
            other.write_text("launcher false\n")
            self.install(prefix, environment, "--build-dir", str(build))
            self.assertFalse(old_link.is_symlink())
            self.assertTrue((config / "gnoblin/conf.d/bingux.kdl").is_symlink())
            self.assertEqual(other.read_text(), "launcher false\n")

    def test_every_plugin_of_the_workspace_is_built_installed_and_has_its_block(self):
        crates = {path.name for path in (ROOT / "shell/plugins").iterdir() if path.is_dir()} - {"hello"}
        self.assertEqual(crates, set(SHELL_PLUGINS), "a plugin crate and SHELL_PLUGINS disagree")
        listed = re.search(r"^SHELL_PLUGIN_CRATES \?= (.*)$", (ROOT / "Makefile").read_text(), re.M)
        self.assertEqual(set(listed.group(1).split()), set(SHELL_PLUGINS), "the Makefile builds other plugins")
        members = (ROOT / "shell/Cargo.toml").read_text()
        for name in SHELL_PLUGINS:
            manifest = (ROOT / "shell/plugins" / name / "Cargo.toml").read_text()
            # The library the compositor loads is named by `[lib] name`, which is what the installer copies.
            self.assertIn('name = "' + library_name(name)[len("lib") : -len(".so")] + '"', manifest)
            self.assertIn('"plugins/' + name + '"', members)
        kdl = (ROOT / "gnoblin/bingux.kdl").read_text()
        self.check_session_file(kdl, "/usr/lib/bingux/plugins", "/usr/bin", "/usr/libexec/bingux")

    def test_the_bingux_os_skeleton_is_kdl_and_includes_the_session_file_and_the_accounts_drop_ins(self):
        package = ROOT / "distro/packages/bingux-os"
        self.assertEqual(sorted(path.name for path in package.glob("*.lua")), [], "the skeleton ships no Lua")
        skeleton = [line for line in (package / "config.kdl").read_text().splitlines() if not line.startswith("//")]
        self.assertEqual(skeleton, ['include "/usr/share/gnoblin/conf.d/*.kdl"', install_shell.GNOBLIN_INCLUDE])
        pkgbuild = (package / "PKGBUILD").read_text()
        self.assertIn('install -Dm644 config.kdl "$pkgdir/etc/skel/.config/gnoblin/config.kdl"', pkgbuild)
        self.assertNotIn(".lua", pkgbuild)
        seeding = (package / "bingux-os.install").read_text()
        self.assertIn("skel=/etc/skel/.config/gnoblin/config.kdl", seeding)
        self.assertNotIn(".lua", seeding.replace("init.lua gnoblin.toml", ""))

    def test_user_install_does_not_take_over_unmanaged_directory(self):
        with tempfile.TemporaryDirectory() as name:
            base = Path(name)
            build, prefix = base / "build", base / "install"
            prefix.mkdir(parents=True)
            marker = prefix / "keep-me"
            marker.write_text("unmanaged\n")
            result = subprocess.run(
                [
                    "python3",
                    str(ROOT / "scripts/install-shell.py"),
                    "--user",
                    "--no-systemd",
                    "--prefix",
                    str(prefix),
                    "--build-dir",
                    str(build),
                ],
                env={**os.environ, "HOME": str(base / "home")},
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("unmanaged directory", result.stderr)
            self.assertEqual(marker.read_text(), "unmanaged\n")

    def test_user_install_rejects_external_qml_directory(self):
        with tempfile.TemporaryDirectory() as name:
            base = Path(name)
            result = subprocess.run(
                [
                    "python3",
                    str(ROOT / "scripts/install-shell.py"),
                    "--user",
                    "--no-systemd",
                    "--prefix",
                    str(base / "install"),
                    "--qml-dir",
                    str(base / "outside-qml"),
                    "--build-dir",
                    str(base / "build"),
                ],
                env={**os.environ, "HOME": str(base / "home")},
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("inside --prefix", result.stderr)

    def test_user_install_manages_systemd_target(self):
        with tempfile.TemporaryDirectory() as name:
            base = Path(name)
            build, prefix = base / "build", base / "install"
            home, config, bin_dir = base / "home", base / "config", base / "bin"
            write_build_fixtures(build)
            bin_dir.mkdir()
            log = base / "systemctl.log"
            fake_systemctl = bin_dir / "systemctl"
            fake_systemctl.write_text('#!/bin/sh\nprintf \'%s\\n\' "$*" >> "$BINGUX_SYSTEMCTL_LOG"\n')
            fake_systemctl.chmod(0o755)
            environment = {
                **os.environ,
                "HOME": str(home),
                "XDG_CONFIG_HOME": str(config),
                "PATH": str(bin_dir) + os.pathsep + os.environ["PATH"],
                "BINGUX_SYSTEMCTL_LOG": str(log),
            }
            subprocess.run(
                [
                    "python3",
                    str(ROOT / "scripts/install-shell.py"),
                    "--user",
                    "--prefix",
                    str(prefix),
                    "--build-dir",
                    str(build),
                ],
                env=environment,
                check=True,
            )
            self.assertIn("daemon-reload", log.read_text())
            self.assertIn("disable quickshell.service bingux.service", log.read_text())
            self.assertIn("enable bingux.target", log.read_text())
            self.assertIn("is-active --quiet gnoblin-session.target", log.read_text())
            self.assertIn("start bingux.target", log.read_text())
            wants = config / "systemd/user/gnoblin-session.target.wants"
            wants.mkdir(parents=True)
            enabled_target = wants / "bingux.target"
            enabled_target.symlink_to(prefix / "lib/systemd/user/bingux.target")
            subprocess.run([str(home / ".local/bin/bingux-uninstall")], env=environment, check=True)
            calls = log.read_text()
            self.assertIn("disable --now bingux.target", calls)
            self.assertFalse(enabled_target.exists())

    def test_installed_uninstaller_survives_missing_systemctl(self):
        with tempfile.TemporaryDirectory() as name:
            base = Path(name)
            build, prefix = base / "build", base / "install"
            home, bin_dir = base / "home", base / "bin"
            write_build_fixtures(build)
            bin_dir.mkdir()
            (bin_dir / "python3").symlink_to(sys.executable)
            environment = {**os.environ, "HOME": str(home), "PATH": str(bin_dir)}
            subprocess.run(
                [
                    "python3",
                    str(ROOT / "scripts/install-shell.py"),
                    "--user",
                    "--no-systemd",
                    "--prefix",
                    str(prefix),
                    "--build-dir",
                    str(build),
                ],
                env=environment,
                check=True,
            )
            subprocess.run([str(home / ".local/bin/bingux-uninstall")], env=environment, check=True)
            self.assertFalse(prefix.exists())

    def test_apps_install_has_no_shell_and_uninstall_restores_everything(self):
        with tempfile.TemporaryDirectory() as name:
            base = Path(name)
            build, home = base / "build", base / "home"
            prefix = home / ".local"
            write_build_fixtures(build)
            # An older install of the same program, and a hand-made entry, are the user's.
            (prefix / "bin").mkdir(parents=True)
            (prefix / "share/applications").mkdir(parents=True)
            older = prefix / "bin/bingux-settings"
            older.symlink_to("/nonexistent/older-bingux-settings")
            entry = prefix / "share/applications/bingux-settings.desktop"
            entry.write_text("[Desktop Entry]\nName=Mine\n")
            before = sorted(str(p.relative_to(prefix)) for p in prefix.rglob("*"))
            environment = {**os.environ, "HOME": str(home)}
            command = [
                "python3",
                str(ROOT / "scripts/install-shell.py"),
                "--apps",
                "--no-strip",
                "--no-cache-update",
                "--prefix",
                str(prefix),
                "--build-dir",
                str(build),
            ]
            for _ in range(2):  # the second run is an upgrade and must not displace its own files
                subprocess.run(command, env=environment, check=True, capture_output=True)
            for program in (
                "bingux-config",
                "bingux-settings",
                "bingux-files",
                "bingux-preview",
                "bingux-preview-host",
                "bingux-taxonomy",
                "bingux-effects",
            ):
                self.assertTrue(os.access(prefix / "bin" / program, os.X_OK), program)
            self.assertFalse((prefix / "lib/ladspa").exists(), "no plugin of Bingux's own is installed")
            for app, mime in (
                ("bingux-settings", "x-scheme-handler/bingux-settings;"),
                ("bingux-files", "inode/directory;x-scheme-handler/bingux-files;"),
                ("bingux-taxonomy", "x-scheme-handler/bingux-taxonomy;"),
            ):
                desktop = (prefix / "share/applications" / (app + ".desktop")).read_text()
                self.assertIn(f"Exec={prefix}/bin/{app} ", desktop)
                self.assertIn(f"Exec={prefix}/bin/{app} ", desktop.split("[Desktop Action", 1)[1])
                self.assertIn("MimeType=" + mime, desktop)
                self.assertTrue((prefix / "share/icons/hicolor/scalable/apps" / (app + ".svg")).is_file())
            # Preview has no desktop actions: its entry is a viewer for pictures and documents.
            preview = (prefix / "share/applications/bingux-preview.desktop").read_text()
            self.assertIn(f"Exec={prefix}/bin/bingux-preview %U", preview)
            self.assertIn("MimeType=image/png;", preview)
            self.assertIn("application/pdf;", preview)
            self.assertTrue((prefix / "share/icons/hicolor/scalable/apps/bingux-preview.svg").is_file())
            self.assertFalse((prefix / "share/metainfo").exists())
            self.assertTrue((prefix / "share/man/man1/bingux-settings.1").is_file())
            search = json.loads((prefix / "share/bingux/search-apps/bingux-settings.json").read_text())
            self.assertEqual(search["command"], [f"{prefix}/bin/bingux-settings"])
            unit = (prefix / "share/systemd/user/bingux-effects@.service").read_text()
            self.assertIn(f"ExecStart={prefix}/bin/bingux-effects run %i", unit)
            # What the user had stays reachable beside the install.
            self.assertTrue((prefix / "bin/bingux-settings.pre-bingux-apps.bak").is_symlink())
            backup = prefix / "share/applications/bingux-settings.desktop.pre-bingux-apps.bak"
            self.assertIn("Name=Mine", backup.read_text())
            # The shell is not part of this install, and the session is untouched.
            for shell_path in (
                "bin/bingux",
                "bin/bingux-searchd",
                "share/bingux/shell",
                "share/gnoblin",
                "lib/systemd/user",
                "share/icons/Adwaita",
            ):
                self.assertFalse((prefix / shell_path).exists(), shell_path)
            self.assertFalse((home / ".config").exists())
            uninstall = [str(prefix / "bin/bingux-apps-uninstall"), "--no-cache-update"]
            subprocess.run(uninstall, env=environment, check=True)
            self.assertEqual(sorted(str(p.relative_to(prefix)) for p in prefix.rglob("*")), before)
            self.assertEqual(os.readlink(older), "/nonexistent/older-bingux-settings")
            self.assertEqual(entry.read_text(), "[Desktop Entry]\nName=Mine\n")

    def test_apps_uninstall_keeps_a_file_changed_after_the_install(self):
        with tempfile.TemporaryDirectory() as name:
            base = Path(name)
            build, prefix = base / "build", base / "home/.local"
            write_build_fixtures(build)
            common = ["--apps", "--no-cache-update", "--prefix", str(prefix)]
            script = str(ROOT / "scripts/install-shell.py")
            subprocess.run(
                ["python3", script, *common, "--no-strip", "--build-dir", str(build)],
                check=True,
                capture_output=True,
            )
            edited = prefix / "share/applications/bingux-files.desktop"
            edited.write_text(edited.read_text() + "# edited by hand\n")
            result = subprocess.run(
                ["python3", script, *common, "--uninstall"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn("changed after the install", result.stderr)
            self.assertEqual(
                [p.name for p in prefix.rglob("*") if p.is_file()],
                ["bingux-files.desktop"],
            )


if __name__ == "__main__":
    unittest.main()
