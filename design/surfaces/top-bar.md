# Top bar

The plugin `shell/plugins/top-bar` is the always-visible bar of the desktop and the popups it owns. It ports `shell.qml`
(the `topBar` window, lines 718-1360), `Pill`, `Bar*`, `Tray`, `SystemIndicators`, `StatusIndicator`,
`NotificationIndicator`, `PrivacyIndicators`, `RecordingIndicator`, `ActivityIndicator`, `SystemMetrics`, `MetricGraph`,
`InputSourceSelector`, `BarTooltip`, `CalendarPopup` and its parts. The spec the port is checked against lists every number
with its QML line; this page records what the port does, how it is wired, and what is blocked.

Status of the port: see "Done and not done" at the end.

## Surface

| Fact          | Value                                                                | QML                            |
| ------------- | -------------------------------------------------------------------- | ------------------------------ |
| Node          | `bingux-top-bar`, band `top`, anchored top, left, right, 32 px high  | `shell.qml:1080-1090`          |
| Reserved room | 32 px at the top edge                                                | `:1080`                        |
| Output        | the primary output only                                              | `design/shell.md`, "Decisions" |
| Fill          | `DeskPaint::Bar` (translucent), 1 px `BarDivider` on its bottom edge | `:1093-1114`                   |
| Blur          | a node effect of the host                                            | `:1099`                        |

Layout: search at the left edge (48 px), the clock pill centred on the bar width, the right zone right-aligned with 2 px
between controls: recording, tray, privacy, metrics, keyboard, More, controls pill, bell. The right zone's budget is
`(bar width - clock width) / 2 - 8`; when it does not fit, the tray and then the metrics pill move into More until the rest
and the More button fit (`crates`: `layout::plan`, tested).

## Data

| Value                                               | Source                                                                              |
| --------------------------------------------------- | ----------------------------------------------------------------------------------- |
| Time                                                | the plugin's clock, read just after each minute (every second with `clock-seconds`) |
| Battery                                             | Gnoblin `Power`                                                                     |
| Volume, microphone mute, microphone apps            | Gnoblin `Audio`                                                                     |
| Microphone and camera in use                        | Gnoblin `Privacy`                                                                   |
| Network, Bluetooth, VPN, night light, power profile | `bingux-system`                                                                     |
| Tray                                                | `bingux-sni`                                                                        |
| CPU, memory, rates, history, processes              | the `bingux-statusd` metrics feed                                                   |
| Calendar events                                     | `org.gnome.Shell.CalendarServer` over D-Bus                                         |
| Unread count, archive pulse                         | plugin events from the notifications plugin                                         |

## Plugin events

The contract is in `design/shell.md`. The bar emits `bingux.panel.request` for the search, notification history and Control
Centre panels (their owners open them under the control's rectangle), and listens to `bingux.panel.opened` and `closed` to
show the selected look of its controls, to `bingux.notifications.count` for the bell and to `bingux.notifications.archived`
for the badge pulse. The recording indicator follows `bingux.capture.state` (the capture plugin's status as JSON: `state`, `countdown`,
`started`, `cleanStop`), counts the seconds itself, and a press on it calls the export `capture::stop` (`src/recording.rs`) with the time the
pointer came onto the indicator when the recording can be trimmed (`cleanStop`), which its tooltip says.

| Event                           | From                          | Arguments                                  |
| ------------------------------- | ----------------------------- | ------------------------------------------ |
| `bingux.panel.request`          | the bar                       | panel, action, x, y, width, height, output |
| `bingux.panel.opened`           | the plugin whose panel opened | panel                                      |
| `bingux.panel.closed`           | the plugin whose panel closed | panel                                      |
| `bingux.notifications.count`    | notifications                 | count                                      |
| `bingux.notifications.archived` | notifications                 | none                                       |
| `bingux.capture.state`          | capture                       | the status, as JSON                        |

## Configuration

```kdl
top-bar {
    path "/path/to/bingux-shell-top-bar"
    clock-seconds false     // desktop.clockSeconds
    metrics true            // desktop.metrics
    context "desktop"       // SessionContext.mode: desktop, locked, greeter or kiosk
}
```

`context` says where the bar runs, as `SessionContext.mode` did, and `DesktopLayout.js` decided from it what the bar holds. The
desktop shows everything. In `locked` the bell and the privacy marks stay and the tray, the More button and the recording
indicator are left out; in `greeter` and `kiosk` (a host that comes before a login, such as the installer) those are left out
too. The search button and the bell are never left out of their places: where the context does not allow them they are drawn at
0.4 opacity and take no pointer and no key, as `StatusBar.qml` shows them disabled. The clock, the controls pill, the metrics pill
and the keyboard selector are in every context. A word that is not one of the four is reported and the setting stays `desktop`.

The environment variables `BINGUX_REDUCED_MOTION`, `BINGUX_SOFTWARE_RENDERING` and `BINGUX_CONTINUING` are read as the QML
reads them.

The bar's zones follow the files the QML shell read (`StatusBar.qml:58-61`; `orderedControls`, `zoneFor`, `chosen`, the spacing and
decoration instances of `shell.qml:722-875`): `desktop.layout` and `desktop.widget_options` of `bingux.toml` when a layout is saved,
else the `order` of `top-bar.ini` that a drag in the QML bar left (`layout::arrange`). The files are watched (a `bingux-config`
`Watch` on its own thread, 500 ms): it reads them when they change and queues the result, and the plugin thread replaces the
model's `arrangement` in the turn the wake asks for, so a layout written while the bar runs is drawn at once (the QML re-read on
change too). A saved layout that is the default one (the search button at the left, the clock in the middle, nothing in the dock,
no spacer, decoration or other widget in the three zones) is laid out as the native bar is, the controls of its `top-right` in its
order; any other is laid out as three rows (`leftControls` at the left edge, `centerControls` centred, `rightControls` at the right,
`Bar::custom`), each 2 px between items, with:

- the search button, the clock and the eight controls in whichever zone the layout puts them (More in the right zone unless the
  layout puts it elsewhere); a control the layout names nowhere is not drawn;
- `spacer:N` (a gap of `widget_options["spacer:N"].width`, 20 by default), `spring:N` (a gap that shares the room a zone has left, 8
  px at least; a zone with a spring is as wide as `zoneBudget` says) and the decorations `label:N` (`widget_options.label`, "Label")
  and `icon:N` (`widget_options.icon`, "starred-symbolic"), 6 px in from each side;
- the overflow rule of a custom layout (`overflowItems`, `shell.qml:952-985`): the zone that lacks room moves its tray, then its
  metrics, then its last items into More: a control, the search button, the clock, the workspace button or a decoration (not a
  spacer or a spring), and More's list draws whichever moved (`Bar::item`);
- the workspace button (`workspaces`, `WorkspaceWidget.qml`): the grid icon and "N \u00b7 Name" of the active workspace ("No
  workspaces" with none), 8 px in from each side and 32 px at least, tooltip "Workspace N: Name"; a press opens the list as a card (`menus::workspace_list`): 240 px wide, the rows 36 px tall and 2 px apart
  (`ActionButton.qml:30`, `WorkspaceWidget.qml:83`) in the popup's 16 px of padding, scrolling past 480 px, each a `desk_button` with
  the grid icon and "N Name" at the left, flat except the active workspace's (`flat: !modelData.active`, `:98-99`); a row shows that
  workspace (`Workspaces::show_by_id`) and closes the list (`:100-104`). The card opens and closes with the popup motion of every
  card of the bar. A layout that names `workspaces` stays native when the rest is native, as the QML's `nativeTopBarLayout` does
  (`Control::Workspaces` in the right zone's order). The widget is in no default layout, as in the QML (`chosen`, `shell.qml:803`);
- the display modes (`DesktopLayout.presentation`, `layout::faces`): the mode is the widget's own `display` in `widget_options`
  unless it is absent or `inherit`, else its zone's `containers[zone].display`, else `native`; `icons` shows the icon, `text` the
  text, anything else both, and a set `label` or `icon` makes the widget custom in any mode. It applies to the search button, the clock,
  the metrics pill, the Control Centre pill, the bell and the tray (each tray item shows its own icon and name unless a person set
  them), as the QML's `appearance` calls do; the recording indicator, the privacy marks, the keyboard selector and More have no
  presentation in the QML and none here.

Not drawn, because the surface they belong to is not the bar: the `dock` and `sidebar` zones (the dock and the sidebar are plugins of
their own and take their layout from their own keys), the `control-centre` zone and the `control-*` and `controls-*` widgets
(`ControlCentreOverview` places them in the card, see `design/surfaces/control-centre.md`), the sidebar's panel widgets
(`terminal`, `notes`, ...) and `extension:` widgets. Extensions are out of scope by decision: "QML shell extensions are not ported;
Gnoblin plugins take their place" (`design/shell.md`, "Native plugins", and the `Extension*.qml` rows of its audit table). A name of
that kind in a bar zone is left out.

## Data sources

| Indicator                                    | Source                                                      | Refresh                                                      | Failure                                                                                                                        |
| -------------------------------------------- | ----------------------------------------------------------- | ------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------ |
| Clock                                        | the system clock                                            | each minute (each second with `clock-seconds`)               | none                                                                                                                           |
| Battery, sound, microphone mute, privacy     | Gnoblin services                                            | change events                                                | the indicator is hidden                                                                                                        |
| Network                                      | `nmcli -t -f DEVICE,TYPE,STATE device` under a 2 s timeout  | every 5 s                                                    | an unsuccessful run is "unknown": no icon                                                                                      |
| Bluetooth                                    | `bingux-system` (BlueZ)                                     | change events, and every 30 s                                | no adapter or powered off: hidden                                                                                              |
| VPN, do not disturb, night light, power mode | `bingux-system`, `gsettings`                                | every 5 s                                                    | the row is hidden or reads "Unavailable"                                                                                       |
| Tray                                         | `bingux-sni` on the session bus                             | change events, and every 30 s                                | no tray                                                                                                                        |
| Metrics, hardware                            | `bingux-statusd`, `$XDG_RUNTIME_DIR/bingux/metrics-v1.sock` | one record a second; reconnect after 250 ms, doubling to 5 s | a record that breaks the contract or a feed silent for 5 s drops the connection; the readout shows "Usage unavailable"         |
| Keyboard layouts                             | the main seat's `input_sources` and `active_input_source`   | their change events                                          | a seat that cannot be read: the selector is not drawn, as the QML does while the desktop state is unavailable; no layout: `--` |
| Calendar events                              | `org.gnome.Shell.CalendarServer` on the session bus         | signals after `SetTimeRange`                                 | "Calendar service unavailable"                                                                                                 |

Blocking calls run on worker threads that hand their findings to the plugin thread through a queue drained every 250 ms.
`config.kdl` chooses the optional status icons: `controls "vpn" "dnd" "night-light" "power"` (the first two by default, as in
the QML).

## Tooltips

A tooltip is a free card of the host (`PopupSpec.free`, `input: false`) that the pointer goes through. It shows after 500 ms of
rest, at once while another tooltip is up or one hid less than a second ago, and fades in over 160 ms; the card is as big as
the bubble measures itself, 8 px under the control and kept 8 px inside the output. The QML bar has no hide delay.

A row of the Processes or Services table has a tooltip of its own (`ProcessTable.qml`): the bubble hangs centred 3 px over the row (under it when there is no room above), 640 px wide at most for a process and 320 for a unit. A process says its name, its application, its command line and its pid; a unit its name and what it describes. A unit's bubble goes by itself after 8 s, a process's stays while the pointer rests.

## Gnoblin gaps

- Keyboard layouts are read from the main seat: `input_sources` (a read-only list of `kind:id` items in the configuration's order,
  such as `xkb:us` and `xkb:gb+dvorak`) and `active_input_source` (the index in use; it also moves when a per-window layout is
  restored on a focus change), both with change events, and the method `select_input_source(index)` (Gnoblin PR 878, `8c2c04616`,
  in the pinned revision). `sources.rs` fills `Keyboard` from them and `Plugin::select_keyboard` makes the call. The selector is
  drawn once the seat tells its list, as the QML draws it once the compositor's input state is available (`StatusBar.qml:205`),
  and reads `--` while the list is empty (`InputSourceSelector.qml:26-31`). The seat carries only ids, so `xkb.rs` makes each
  layout's words: the label is the layout code in capitals with its variant after it (`US`, `GB dvorak`), cut to 12 characters as
  the QML cuts it, and the name in the menu and the tooltip is the one in XKB's registry (`rules/base.xml` of xkeyboard-config,
  read from `XKB_CONFIG_ROOT` or `/usr/share/X11/xkb`): "English (US)", "English (UK, Dvorak)"; a layout the registry lacks is
  named by its id. Super+Space and Super+Shift+Space are bindings on the main seat (`bind_cycle`) and work as the QML's shortcut
  session does (`InputSourceSelector.qml:105-143`): each press lights the next row of the menu (the previous one with Shift) and
  asks for that layout at once, and the menu stays up while Super is down. A binding hears no release, so the plugin keeps an
  input filter (`Host::input_filter`) for its whole life that follows the Super keys: it holds which are down, sets a flag and wakes
  the plugin thread when one goes up, and passes every event on (its cost is a keysym compare on each key). A filter installed
  when the binding fires could come after a quick tap's release, so the press checks the held keys when it is handled and closes
  the menu at once when none is down; otherwise the wake closes it in the plugin's next turn (`finishCycle`). A press
  that comes while a call is out replaces any layout still waiting (`pendingSource`), and the last one goes when the call returns.
  The lock screen is a program and has no seat to read, so the plugin exports the same list as `top-bar::keyboard` (the layouts
  with the words above, and the one in use) and takes a choice as `top-bar::keyboard-select TYPE ID`, which asks the seat for that
  layout and leaves the bar's menu and selection state alone (`Plugin::select_layout`).
- Screen sharing, recordings by other applications and location need a capture list and a location-in-use property the SDK
  lacks (Gnoblin issue #964). Their indicators and stop actions are not drawn. `Privacy.camera_in_use` also turns on while a screen
  is shared (Gnoblin issue #959), so the camera mark shows for a screen share until that is fixed.

## Done and not done

Done: the pure logic of the bar (overflow plan, popup placement, configuration, clock, metrics wording, tooltip timing) with
unit tests, the status marks, metric graph and pill extensions in `bingux-ui`, the bar root, tooltips, every data source above
and the More popup.

Not done: parity, QML removal. The calendar, the metrics popup, the keyboard layout menu and the tray menus are done (below).

## Metrics popup, tooltips and calendar: what was added after the first port

- **Monitor choices** are read from and written to `~/.config/bingux/monitors.ini` (`[General]`, one `name=true|false` line per
  monitor, the file Qt's `Settings` wrote), so the readout keeps them across sessions. The last monitor on stays on. There is no
  `monitors` key in `config.kdl`: the file is the one place the choice lives.
- **Services page**: `systemctl --user|--system list-units --type=service --all --output=json` on a worker thread when the page
  opens, when the User/System switch changes and every 10 s while the page shows; a list that cannot be read shows "Could not
  read services" with Try again instead of an empty table. Start, stop and restart (row menu) run `systemctl --no-ask-password`
  and read the list again; a success is confirmed for 4 s, a failure stays until the next action. The table is bingux-ui's desktop
  table (search, sort, selection, row tooltips, sideways scroll when its columns do not fit); a unit's row is two lines, the
  name and the description. A list that cannot be read and a failed action are state messages (a glyph, a title, a detail line
  and Try again), as in the QML. The Processes table shows an application's own icon, found from the desktop entries by the
  rules of `ProcessApplications.js` (without the QML's last guess, `heuristicLookup`, which is the last part of a
  reverse-domain id here).
- **Tray menus and the keyboard layout menu** are bingux-ui's desktop menu (`desk_menu`), opened by the bar's own root, which
  has the host's popup backend: the card is a popup of the bar's surface, 8 px under its control with its right edge on the
  control's, kept 8 px inside the output, and it closes on a press outside it (the press is swallowed), on Escape and when a row
  is chosen. The plugin reads the tray item's menu on its worker and hands it to the root (`BarMenus` in the model); a hidden
  entry is left out, a separator is a line, an entry with children is a page under a Back button, a tick marks a checked entry,
  and a menu with nothing to choose is not opened. Choosing an entry tells the item (`Event` with `clicked`). The layouts menu
  is a compact list 260 px wide: the heading "Keyboard layout", a row for each layout with a tick on the one in use, and under
  them "Could not change keyboard layout" in amber after a choice that failed. `sources.rs` sets `Keyboard.available` once the seat
  tells its list, and a list with no layout draws `--` and chooses nothing: no tooltip, no menu, and Super+Space does nothing. A
  row calls `select_input_source` and closes the menu when the seat reports that layout as the one in use (the call is switched at
  once and has no answer, so the report is what ends it; a layout already in use ends it with no call, and a seat that says nothing
  for 3 s is a failure), a failure opens it again with the line, and a
  press on the selector while a call is awaited opens nothing. The layout in use is
  lit with the selection fill when the menu opens and the arrows go on from it (`DeskMenu::choice`, the QML's selection
  rectangle); the yellow line is a fixed colour as in the QML. The menu that Super+Space opens is `DeskMenu::passive`: it takes no
  keyboard, so the window being typed in keeps it (`keyboardInteractive: !root.cycling`). The bar's root hears the right and
  middle buttons too (the host forwards them to it), which is how a tray item gets its menu and its secondary action.
- **Tray reads**: the worker reads the watcher's list and each item's properties at start, and again when its watch fires (an item
  registers or goes, `NewIcon`, `NewStatus`, `NewTitle`, `NewToolTip`, `PropertiesChanged`, a menu change) and every 30 s as a safety
  net; there is no timer after a change. An item that is listed and does not answer keeps what was last read of it, so one failed
  read does not take an icon out of the bar, and one that never answered is not shown until a later read finds it ready: Quickshell's
  host does not show an item before its properties came either, and does not read it again (`StatusNotifierItem::onGetAllFailed`,
  "almost definitely broken"), where this one reads again on any of the signals above. What could not be read, and a tray that
  could not start or hear changes, is a warning in the plugin's log, once.
- **Tooltips** follow their words: the plugin asks again whenever its loop is woken (a worker's result, a notification count
  event), and the bubble shows the new text in place (the QML's `text` is a binding).
- **Calendar**: the month grid slides to the next or previous month over 240 ms along an out cubic (`slide_pages`), and takes
  the keyboard when the popup opens: arrows move the day, Home goes to today, Page Up/Down a month (with Ctrl a year). The QML
  retraces a reversed slide and coalesces fast clicks; here a new month during a slide starts a fresh slide. The Today button
  fades to 45 % over 120 ms while the selected day is today, as the QML's does. A tray item that names no icon and calls itself
  Tailscale draws the QML's built-in glyph (a stem, a bar and three dots in the accent).
  The agenda's states (loading, could not load, no calendar connected, no events) are the compact `StateMessage` the popup
  uses (`emptyAgenda`): a 16 px glyph, or a spinner while loading, left of left-aligned text, the whole block centred in the
  144 px card with 12 px kept to its edge. A neutral title is muted and a danger one is the text ink. The spinner is bingux-ui's `desk_spinner` (`PreviewSpinner.qml`: a 2 px ring at 20 % of the muted ink with a half arc in the full ink, turning once in 850 ms, 16 px here). The stacked,
  centred treatment is the sidebar's and is not drawn here.
- **Free cards** (tooltips) sit in a layer that takes no pointer, so the bar keeps its hover while a tooltip is up.
