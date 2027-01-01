# System services: what the shell and Settings read and change

The Quickshell shell (`shell/bingux`) reads system state with Python helpers, `nmcli` and Quickshell's service modules.
Settings (`apps/settings`) reads the same state with `nmcli`, `bluetoothctl`, `busctl`, `upower` and `powerprofilesctl`.
This page inventories both: which service or program, which state, which action. It then says where each domain lives
now that the shell is rebuilt as Gnoblin plugins (`design/shell.md`).

The rule: a domain the shell and Settings both need has one Rust API in `crates/system` (`bingux-system`). A domain that
Gnoblin's services already give plugins stays on Gnoblin for the shell. A domain only Settings uses stays in Settings.

## What the QML shell reads and changes

| Source                                                             | Service or program                                                                                                                                                                                                                              | State it reads                                                                          | Actions it takes                                                                     |
| ------------------------------------------------------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------ |
| `ControlCentreServices.qml` with `control-centre-services.py`      | NetworkManager through `nmcli`; `mullvad` and `tailscale` CLIs                                                                                                                                                                                  | VPN rows: Mullvad, Tailscale (peers, exit node, flags), NM VPN profiles                 | Connect and disconnect a row; choose a Tailscale exit node; set four Tailscale flags |
|                                                                    | `org.freedesktop.UPower.PowerProfiles` (or `net.hadess.PowerProfiles`) over D-Bus                                                                                                                                                               | Power modes and the active one                                                          | Set `ActiveProfile`                                                                  |
|                                                                    | GSettings `org.gnome.desktop.notifications` and `org.gnome.settings-daemon.plugins.color`; `org.gnome.SettingsDaemon.Color`                                                                                                                     | Do Not Disturb (`show-banners`), night light on/off and whether it is active            | Write `show-banners` and `night-light-enabled`                                       |
|                                                                    | `gnome-session-inhibit` or `systemd-inhibit`                                                                                                                                                                                                    | Whether an inhibitor tool exists                                                        | Keep Awake: hold an idle and sleep inhibitor                                         |
|                                                                    | `https://ipapi.co/json/`, gated by `bingux-config get privacy.public_ip_lookup`                                                                                                                                                                 | Public address, provider, country                                                       | None                                                                                 |
| `ControlCentreDetails.qml`                                         | NetworkManager through `nmcli`                                                                                                                                                                                                                  | Connections (`UUID,TYPE,NAME,DEVICE`), Wi-Fi radio, Wi-Fi networks in range             | `connection up/down uuid`; `radio wifi on/off`; rescan with the list                 |
|                                                                    | `Quickshell.Bluetooth` (BlueZ)                                                                                                                                                                                                                  | Default adapter, enabled, discovering, devices (paired, connected)                      | Discovery while the page is open; connect                                            |
|                                                                    | `Quickshell.Services.Pipewire`                                                                                                                                                                                                                  | Sinks and sources, defaults                                                             | Choose the default sink or source                                                    |
| `SystemIndicators.qml`                                             | `nmcli -t -f DEVICE,TYPE,STATE device`, every 5 s                                                                                                                                                                                               | Link kind: Wi-Fi, wired, VPN, other, offline                                            | None                                                                                 |
|                                                                    | `Quickshell.Services.UPower`, `Pipewire`, `Bluetooth`                                                                                                                                                                                           | Battery level and state, default sink volume and mute, adapter and connected devices    | Mute, volume by wheel                                                                |
| `BatteryStatus.qml`                                                | The display battery of `SystemIndicators`                                                                                                                                                                                                       | Percentage text                                                                         | None                                                                                 |
| `InputSourceSelector.qml`                                          | Gnoblin 0.1: `bingux-statusd` (compositor socket `input.sources`, `input.current_source`) and `gnoblinctl`; Gnoblin 0.2: the main seat's `input_sources`, `active_input_source` and `select_input_source` (`top-bar`); none for the lock client | Input sources and the current one                                                       | `gnoblinctl input select <type> <id>` (Gnoblin 0.1)                                  |
| `PrivacyState.qml` with `microphone-status.py`, `camera-status.py` | `pactl subscribe` and `pactl -f json list sources`, `source-outputs`; `pw-dump -N --monitor`                                                                                                                                                    | Who captures the microphone, the camera, the screen                                     | None (Gnoblin's `Privacy` service carries the same facts on 0.2)                     |
| `session-activity.py`                                              | `org.gnome.Mutter.IdleMonitor` over D-Bus                                                                                                                                                                                                       | AFK transitions                                                                         | None                                                                                 |
| `SessionOsd.qml`                                                   | `Quickshell.Services.Pipewire`                                                                                                                                                                                                                  | Default sink and source level and mute                                                  | None                                                                                 |
| `Tray.qml`, `TrayMenu.qml`                                         | `Quickshell.Services.SystemTray` (StatusNotifierItem and `com.canonical.dbusmenu`)                                                                                                                                                              | Items (id, title, icon, tooltip, status, has menu), menu trees                          | `activate`, `secondaryActivate`, `scroll`, menu entry events                         |
| `bingux-statusd` (`services/statusd`)                              | `gnoblinctl` (outputs, session signals), `pactl`, `/proc`, `/sys`                                                                                                                                                                               | Metrics, microphone captures, the lock screen's OSD feed (`services/statusd/README.md`) | OSD records, starting `bingux-lock.service`                                          |

Brightness has no reader in the QML shell today: the control centre links to Display settings, and the brightness keys
are Gnoblin's `media-keys` business.

## What Settings implements

| Page and file                                    | Service or program                                                                                    | State                                                                                 | Actions                                                                  |
| ------------------------------------------------ | ----------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------- | ------------------------------------------------------------------------ |
| Network: `network/model.rs`                      | `nmcli general`, `radio`, `device show`, `connection show`; `/sys/class/rfkill`                       | Overview: state, connectivity, radios, devices with addresses, VPN profiles, airplane | Wi-Fi radio; airplane mode through `rfkill`                              |
| Wi-Fi: `network/wifi/nm.rs`                      | `nmcli device wifi list`, `connection show`, `connection add/up/down/delete`                          | Networks in range, saved profiles, secrets                                            | Scan, join (open, password, hidden, 802.1X), connect, disconnect, forget |
| Ethernet and devices                             | `nmcli device connect/disconnect`                                                                     | Device state                                                                          | Connect or disconnect a device                                           |
| VPN: `network/vpn.rs`, `vpn/bus.rs`, `vpn/nm.rs` | `nmcli connection up/down/delete id`; `busctl` on `Settings.Connection`                               | VPN profiles; WireGuard peers and secrets                                             | Bring a VPN up or down; delete; read and write peers                     |
| Bluetooth: `bluetooth.rs`                        | `bluetoothctl` (`list`, `show`, `devices`, `info`, `scan on`), `busctl` for `Alias`                   | Adapter, devices with battery and icon, rfkill block                                  | Power, visibility, scan, pair, connect, trust, rename, forget            |
| Power: `power.rs`                                | `upower -e`, `upower -i`; `gdbus` `GetHistory`; `powerprofilesctl`; `date +%z`; GSettings             | Battery with history and health; power modes; idle, lock and suspend settings         | Set the power mode; write the GSettings keys                             |
| Displays: `displays.rs`                          | `busctl --user` on `org.gnome.Mutter.DisplayConfig`; `gnoblinctl monitor list`; GSettings night light | Monitors, modes, scale, transform, layout; night light                                | `ApplyMonitorsConfig` (trial, keep, revert); night light keys            |
| Keyboard: `keyboard/sources.rs`                  | The Lua configuration file; `ibus list-engine`; `evdev.xml`; `gnoblinctl config reload`               | Configured input sources, the catalogue                                               | Add, remove, reorder sources; per-window setting                         |
| Sound: `sound.rs`, `sound/`                      | `wpctl status/get-volume/inspect/set-*`, `pactl --format=json`, `pw-dump`, `pw-record`                | Devices, streams, levels, channel mix, cards                                          | Volume, mute, default device, routing, channel mix, speaker test         |
| Everything else                                  | `timedatectl`, `gsettings`, `mmcli`, `nmcli connection modify`                                        | Date and time, appearance, mobile broadband, profile editors                          | Settings only                                                            |

## Where each domain lives now

| Domain                               | Shell                                                                       | Settings                                                 | Home of the code                         |
| ------------------------------------ | --------------------------------------------------------------------------- | -------------------------------------------------------- | ---------------------------------------- |
| Network, Wi-Fi, radios, airplane     | `bingux-system` `network`                                                   | `bingux-system` `network`                                | `crates/system/src/network`              |
| VPN rows, WireGuard settings         | `bingux-system` `vpn` (and `network` for the profiles)                      | `bingux-system` `vpn` and `network`                      | `crates/system/src/vpn`                  |
| Bluetooth                            | `bingux-system` `bluetooth`                                                 | `bingux-system` `bluetooth`                              | `crates/system/src/bluetooth.rs`         |
| Power mode, battery detail           | `bingux-system` `power` for the mode; Gnoblin `Power` for the bar's battery | `bingux-system` `power`                                  | `crates/system/src/power.rs`             |
| Brightness                           | `bingux-system` `brightness`                                                | Not on a Settings page yet; `Brightness` is ready for it | `crates/system/src/brightness.rs`        |
| Display layout, night light          | `bingux-system` `display` (night light, active state)                       | `bingux-system` `display`                                | `crates/system/src/display.rs`           |
| Keyboard layouts                     | `bingux-system` `keyboard` (switch); Gnoblin for the current source         | `bingux-system` `keyboard`                               | `crates/system/src/keyboard.rs`          |
| System tray                          | `bingux-sni`                                                                | Not used                                                 | `crates/sni`                             |
| Notifications, Do Not Disturb        | Gnoblin `Notifications`                                                     | GSettings pages (local)                                  | Gnoblin                                  |
| Audio devices, levels, streams       | Gnoblin `Audio`                                                             | Local (`sound.rs`)                                       | Gnoblin; `apps/settings/src/pages/sound` |
| MPRIS                                | Gnoblin `Media`                                                             | Not used                                                 | Gnoblin                                  |
| Battery for the bar                  | Gnoblin `Power`                                                             | `bingux-system` `power` (detail)                         | Gnoblin                                  |
| Privacy (microphone, camera, screen) | Gnoblin `Privacy`                                                           | Not used                                                 | Gnoblin                                  |
| Idle and AFK                         | Gnoblin `idle`                                                              | Not used                                                 | Gnoblin                                  |

### What Settings keeps local, and why

- **Sound:** the page is built on PipeWire's graph (`wpctl status`, `pw-dump` for cards and routes, `pw-record` for the
  level meters, a channel mixer, the speaker test and the effects chain in `bingux-audio-effects`). None of that is
  state the bar shows. The bar's volume, mute and default device come from Gnoblin's `Audio`, which reads the same
  PipeWire graph, so the two cannot disagree about it.
- **Profile editors:** `connection_editor`, `network/profile/*`, Ethernet profiles, the hotspot, proxy, data-usage
  limits, VPN import and creation, and the mobile broadband pages (`mmcli`, APNs) change a profile's properties with
  `nmcli connection modify` and friends. The shell never edits a profile, so these stay beside the pages that use them.
- **Power settings:** idle delay, screen lock, automatic suspend and the power button are GSettings keys that only the
  Power page shows.
- **Displays read-only fallback:** `gnoblinctl monitor list`, used only when `DisplayConfig` cannot be read.
- **Do Not Disturb:** Gnoblin's notification service owns it for the shell.

## `bingux-system`

One module per domain. Every API is blocking, takes a `Bus` (`Bus::system()`, `Bus::session()` or `Bus::at(address)`),
and returns plain serde types. A `Watch` (`watch()` on each backend) says when to read again; it is a hint, so a burst of
signals is one notification, and dropping it ends its thread. Errors are `bingux_system::Error { kind, message }`: the
message keeps the service's own words (a D-Bus error name included) and callers write the sentence a person reads.

| Module       | Service                                                         | Snapshot                                                           | Actions                                                                                                                                                                                                                                                                                                                     |
| ------------ | --------------------------------------------------------------- | ------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `network`    | `org.freedesktop.NetworkManager`                                | `overview()`, `wifi()`, `connections()`                            | `set_wifi_enabled`, `set_wwan_enabled`, `rescan`, `connect_saved`, `connect_new`, `connect_hidden`, `connect_enterprise`, `disconnect`, `forget`, `saved_secret`, `set_device_connected`, `up_by_id`, `up_by_uuid`, `up_on_device`, `down_by_id`, `delete_by_id`; free functions `airplane_blocked` and `set_airplane_mode` |
| `vpn`        | NetworkManager settings; `mullvad` and `tailscale` programs     | `Vpns::rows()`; `ConnectionSettings::get_settings`, `get_secrets`  | `Vpns::set_connected`, `set_tailscale_exit_node`, `set_tailscale_flag`; `ConnectionSettings::update`                                                                                                                                                                                                                        |
| `bluetooth`  | `org.bluez`                                                     | `state()`                                                          | `set_powered`, `set_discoverable`, `rename`, `set_trusted`, `remove`, `connect`, `disconnect`, `pair_and_connect`, `scan()` (a guard)                                                                                                                                                                                       |
| `power`      | `org.freedesktop.UPower`, `PowerProfiles`                       | `battery()`, `charge_history()`, `profiles()`                      | `set_profile`                                                                                                                                                                                                                                                                                                               |
| `brightness` | `org.freedesktop.login1` and `/sys/class/backlight`             | `backlight()`                                                      | `set_fraction`                                                                                                                                                                                                                                                                                                              |
| `display`    | `org.gnome.Mutter.DisplayConfig` (Gnoblin serves it), GSettings | `Displays::layout()`, `night_light_active()`, `NightLight::read()` | `Displays::apply` (temporary or persistent), `NightLight` setters                                                                                                                                                                                                                                                           |
| `keyboard`   | The Lua configuration, `gnoblinctl`                             | `read_file`, `catalog`                                             | `edit_file`, `write_file`, `select`                                                                                                                                                                                                                                                                                         |

### Behaviour kept from Settings

The state types carry the strings Settings drew from `nmcli`, so its pages are unchanged: device state words
(`connected`, `connecting (config)`), `connectivity` words, radio words (`enabled`, `disabled`, `missing`), Wi-Fi
security from the access point flags in the words `nmcli` printed (`WPA2 WPA3`, `802.1X`), one network per name (the
joined access point, else the strongest), and name-sorted lists. Activation waits for the result and fails with
`Connection activation failed: (7) Secrets were required, but not provided.` in `nmcli`'s sentences, which Settings
matches on. A failed join deletes the profile it created.

Two things differ from the CLIs and are deliberate: Bluetooth discovery is one `StartDiscovery` held by a `Scan` guard
(BlueZ ends it when the process goes) instead of `bluetoothctl scan on` in 25 s rounds, and the power profile list comes
from the daemon's `Profiles` property, reversed the way `powerprofilesctl list` prints it.

### Not reachable from the box tests

Real NetworkManager, BlueZ, UPower, logind and Mutter are not on the build box, so every backend is tested against fake
services on a private bus (below). Behaviour that depends on a real daemon's details is marked in the code and listed
here:

- The VPN `device` of an active profile is the first device NetworkManager lists on the active connection, which for a
  plugin VPN may be the parent device rather than the tunnel.
- `Wifi::networks` takes the cached scan; a fresh scan is `rescan()` and then another read.
- IPv6 name servers are not listed, as before (the old `nmcli` field list asked only for `IP4.DNS`).

## `bingux-sni`

`Tray::start(bus)` serves `org.kde.StatusNotifierWatcher` when the name is free, and registers a host
(`org.kde.StatusNotifierHost-<pid>-<n>`). When another watcher owns the name it is a plain host of that one. A watcher
this process serves drops an item whose bus name vanishes.

The watcher has a connection of its own, made by `Bus::serve`: the connection answers method calls before it requests
the name, so an application that registers its item as soon as the watcher name appears is answered. An object added
with `object_server().at` on a connection that is already up has no such promise: zbus starts that dispatcher without
waiting for it, and a call that arrives first is dropped and its caller waits for the method timeout (zbus issue 1109).

- `items()`: every registered `Item` read fresh: `key`, `id`, `title`, `category`, `status` (`Passive`, `Active`,
  `NeedsAttention`), `icon_name`, `icon_theme_path`, `icon_pixmaps` (ARGB32, `to_rgba()`), attention and overlay icons,
  `tooltip`, `item_is_menu`, `menu`.
- `watch()`: fires on registration changes, `New*` signals, property changes and menu layout updates.
- `activate`, `secondary_activate`, `context_menu`, `scroll`: the item's methods.
- `menu(item)`: the whole `com.canonical.dbusmenu` tree as `Menu { revision, root }` of `MenuItem` (label with
  `text()` for the mnemonic-free text, enabled, visible, separator, icon name or data, toggle kind and state,
  shortcuts, children). `about_to_show` and `menu_event` (`Clicked`, `Hovered`, `Opened`, `Closed`) are the rest of the
  protocol.

## Tests

`cargo test` in `crates/system` and `crates/sni` needs `dbus-daemon` and nothing else. `bingux_system::testing`
(feature `testing`) starts a private `dbus-daemon` (`PrivateBus`) and a scriptable service (`Fake`: properties,
`PropertiesChanged`, an object manager, typed method handlers, signals). The suites build a fake NetworkManager (devices,
access points, profiles, activation with success and refusal), BlueZ, UPower and the power profiles daemon, logind with a
fake backlight directory, Mutter's `DisplayConfig`, fake `mullvad` and `tailscale` programs, and a StatusNotifierItem
with a dbusmenu. `apps/settings` keeps its own tests; the ones that parsed `nmcli` output for code that moved are
replaced by the suites above.
