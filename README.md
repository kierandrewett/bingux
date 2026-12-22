# Bingux

Bingux is a Wayland desktop shell. It provides a top bar, dock, application
search, notifications, media controls and a sidebar for notes, a terminal
and system information.

Bingux runs on [Gnoblin](https://github.com/kierandrewett/gnoblin). Gnoblin
manages windows and the login session; Bingux draws the desktop controls.
Other compositors with layer-shell support can run the general interface,
but some window controls and shortcuts require Gnoblin.

## Install

The supported source-install path is a managed per-user install:

```sh
make doctor
make install-user
```

Everything is kept under `$XDG_DATA_HOME/bingux` (normally
`~/.local/share/bingux`). Only convenience symlinks in `~/.local/bin` and
`~/.config/systemd/user` point into that directory. Set `USER_PREFIX` to use a
different absolute location. The shell runtime is built from source as
`bingux-shell` (see `docs/standalone.md`); no separate Quickshell install is
needed.

Remove the complete managed payload with:

```sh
make uninstall-user
# or, when ~/.local/bin is on PATH:
bingux-uninstall
```

Removal stops Bingux and deletes the install root while preserving
`$XDG_CONFIG_HOME/bingux` user settings. For package builds, use the separate
staging flow documented in [package management](docs/package-management.md).

A package install needs no Gnoblin configuration: Gnoblin loads the Bingux
integration, `/usr/share/gnoblin/conf.d/bingux.lua`, from its system drop-in
directory. The managed installer links its own copy into
`~/.config/gnoblin/conf.d` and adds the loader to your `init.lua` itself. Bingux
user settings remain under `$XDG_CONFIG_HOME/bingux`.

Signed package repositories for Fedora, Debian 13 and Arch, each with a `stable`
and a `nightly` channel, are described in
[package management](docs/package-management.md#package-repositories).

The packages are `bingux` (the desktop and every core service, including the
sound effects engine and the configuration command) and the apps `bingux-settings`,
`bingux-files`, `bingux-calendar`, `bingux-preview` and `bingux-taxonomy`. They are written with pkgsmith for Fedora 43,
Debian 13 and Arch Linux (`make prefix`, then `make packages`) and published at
`repo.gnoblin.org`; see [package management](docs/package-management.md) and
[packaging](docs/packaging.md). The repository does not publish a ready package
until a clean build and a fresh install test pass.

For an isolated source run, see [portable testing](docs/portable-testing.md).

See [dock application menus](docs/dock-menus.md) for window and application actions.

See [sidebar panels](docs/sidebar-loading.md) for loading and retained content.

See [desktop panels](docs/popup-loading.md) for first opening and dismissal.

See [portals](docs/portals.md) for the Screenshot backend, its permission rules and the known state of each portal interface.

See [secure session locking](docs/locking.md) for the lock screen.
[Bingux OS](distro/README.md) is the live image, with its [login screen](docs/login-screen.md);
[installing Bingux OS](docs/installer.md) covers the installer.
For shell behaviour and configuration, see the [shell guide](shell/bingux/README.md).
If something does not start or shows no data, see [troubleshooting](docs/troubleshooting.md).

[Bingux Settings](docs/settings.md) is the graphical front for shell and
system settings; [configuration](docs/configuration.md) covers the file and CLI.
[Bingux Files](docs/files.md) is the file manager: tabs, drag and drop, drives,
and the same file view as the file chooser.

## Source layout

| Directory                       | What lives there                                                                                                                                                                                                                           |
| ------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `apps/`                         | Programs you launch: Settings, Files, Preview, Calculator, Weather, Media, Calendar, Text Editor, the unshipped Browser and the component catalogue (`apps/taxonomy`); see `apps/README.md`.                                               |
| `crates/`                       | Rust libraries the apps and services share: the design system (`crates/ui`), the configuration store (`crates/config`), the file model, search, previews, data usage, text, weather, media and calendar.                                   |
| `services/`                     | Background programs and helpers: search and status daemons, the portal backend, the session and shell helpers, the preview host and the sound effects engine.                                                                              |
| `bsm/`                          | The Bingux Session Manager: one directory per crate (`core`, `manager`, `compositor`, `host`, `helper`, `appearance`, `proto`).                                                                                                            |
| `shell/`                        | The desktop shell: the QML reference (`shell/bingux`) with its Quickshell-based runtime (`shell/runtime`), patches and terminal widget, and the native Gnoblin plugins (`shell/plugins`, `shell/host`) that replace it surface by surface. |
| `gnoblin/`                      | What Bingux installs into the Gnoblin compositor: the Lua modules.                                                                                                                                                                         |
| `native/`                       | C and C++ QML plugins: the background effect, text layout and Wayland launch activation.                                                                                                                                                   |
| `helpers/`                      | Standalone C helpers: the audio meter, the image clipboard and the GTK window frame helper.                                                                                                                                                |
| `tools/`                        | Command-line tools: `binguxctl`.                                                                                                                                                                                                           |
| `vendor/`                       | Forked third-party Rust crates (Freya and winit).                                                                                                                                                                                          |
| `data/`, `pkgsmith/`, `distro/` | Files that are installed as they are (units, policy, PAM, AppStream, man pages); the pkgsmith package scripts; the Bingux OS image and installer.                                                                                          |
| `docs/`, `design/`              | User and developer documentation; design rationale and rules.                                                                                                                                                                              |
| `scripts/`, `tests/`            | Build, install and lint scripts; component, input and integration checks. `scripts/test-desktop` starts an isolated nested desktop.                                                                                                        |

A complete install includes the native QML plugins (`effects`, `text-layout`, `wayland-sync`) and the QML files. Quickshell and every Qt plugin must use a compatible Qt build.

## Development

Run an isolated desktop with the dependencies listed in the testing guide:

```sh
scripts/test-desktop --check
scripts/test-desktop
```

The preview uses temporary settings. Tests that access system services can
still change the host if you use their controls. See the testing guide for
which features work on other compositors.
