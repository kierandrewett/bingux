# The Bingux shell on Gnoblin

The Bingux desktop shell (the top bar, the dock, the wallpaper, notifications, the OSD and every other surface) runs
as Gnoblin plugins. Each plugin draws its surfaces with bingux-ui. The Quickshell shell in `shell/bingux` is the
reference: each surface is ported to look and behave the same (layout, sizes, colours, type, motion and input), and
the QML for a surface is removed once its plugin passes the parity checks below.

## Rules

- Parity is the bar for done. A ported surface matches the QML surface in layout, sizes, colours, typography,
  animation curves and durations, keyboard and pointer behaviour, and empty, loading and error states. Where the QML
  depends on a GPU effect, the port matches the GPU look, not the software fallback.
- bingux-ui is the only UI boundary. Plugin and shell crates never name `freya`, `freya-core`, `torin` or `skia`;
  `scripts/ui-lint.py` fails on it. What a plugin needs and bingux-ui lacks is added to bingux-ui as a general
  component or API, with its taxonomy entry, under the rules of "Changing bingux-ui" in `CONTRIBUTING.md`.
- No shell-only special cases where a general form exists. A component built for the shell must also make sense in
  an app, or say in its doc comment why it cannot.
- Gnoblin's rules hold: the compositor draws no UI, plugins draw into `buffer` nodes, and `config.kdl` decides which
  plugins run. Where Gnoblin lacks something the shell needs (the active keyboard layout, partial texture uploads
  for plugin buffers, the blur plugin honouring tags on plugin buffer nodes, a transform pivot), it is added to
  Gnoblin in its own change; Bingux does not work around it.
- A plugin's nodes are its own. Gnoblin gives a plugin the node that already holds a name, whoever made it, so the host scopes
  every node name to the plugin (its file name): two plugins that both open a popup or a card get two nodes and two groups, and
  one's `destroy` cannot take the other's away. A node that leaves the tree anyway (the compositor removed it, or its parent
  went) is reported once as `Event::NodeGone`, and a write the compositor refuses as `no such node` is told the same way. The
  host then stops writing to it: a surface's slot is made again at the next settle, a popup is closed and its opener is told
  (`Hooks::on_close`), and nothing is retried on every frame.
- Nothing polls. A content that must follow its output (the dock's margins and the place of its menus) is told: after a mode,
  scale, place or role change has settled, the host calls `Content::output_changed` once with the output as it is, then paints
  the content. A content that counts the popups it opened (`EmbedPopups::open_count_of`) is woken when one goes (`Hooks::on_close`
  and `EmbedPopups::set_waker`), and one that must act at a time (a menu's opener root leaving after its fade) names that time
  in `next_frame_due`; a wake that is always "a moment from now" never comes.

## Crates

| Crate or folder                    | Holds                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| ---------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `crates/ui` (`bingux-ui`)          | The `embed` feature: a bingux-ui root rendered into a caller-owned RGBA buffer with forwarded input, tile damage and a next-frame time, no window; the popup backend as a trait a host provides; the element and hook re-exports a plugin needs so it never names Freya. The `desktop` components the shell is built from (bar controls, pills, popup cards, notification and OSD cards, dock tiles), with taxonomy entries. `winit` becomes a default feature, so apps keep working. |
| `shell/host` (`bingux-shell-host`) | A surface on Gnoblin: one `buffer` node per output in its band, reserved space, popups as their own buffer nodes over an outside-click catcher, input from `NodeEvent`, cursor shape, node effects for corners, shadows, borders and backdrop blur, compositor-side motion, and the program-plugin event loop. It depends on `gnoblin` and on `bingux-ui` with `embed`, never on Freya.                                                                                               |
| `crates/system` (`bingux-system`)  | System backends shared by Settings and the shell (network, VPN, Bluetooth, sound, power, display, brightness), moved out of `apps/settings` so the two cannot drift.                                                                                                                                                                                                                                                                                                                  |
| `crates/sni`                       | The system tray: StatusNotifierItem host and `com.canonical.dbusmenu`.                                                                                                                                                                                                                                                                                                                                                                                                                |
| `shell/plugins/<surface>`          | One Gnoblin plugin per surface. A plugin wires services to `desktop` components and a surface; it holds no styling of its own. One Cargo workspace at `shell/Cargo.toml` holds the host and the plugins.                                                                                                                                                                                                                                                                              |

## Surfaces

| Plugin           | Reference QML (`shell/bingux`)                                                                                                                                                                                                                                                                                                  | Quickshell process today |
| ---------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------ |
| `wallpaper`      | Wallpaper, WallpaperShell, DesktopMenu                                                                                                                                                                                                                                                                                          | `wallpaper`              |
| `top-bar`        | `shell.qml` top bar, Bar\*, Pill, Tray, TrayMenu, SystemIndicators, StatusIndicator, NotificationIndicator, PrivacyIndicators, RecordingIndicator, BatteryStatus, WorkspaceWidget, InputSourceSelector, SystemMetrics, MediaControls, BarTooltip, CalendarPopup and Calendar\*, ApplicationLauncher (the calendar's app button) | `desktop`                |
| `control-centre` | ControlCentre and ControlCentre\*, ControlRow, ControlSwitch, ControlGroupPreview, SessionPower (the power options page), HardwareDetails, ProcessorDetails, ServicesPanel, TailscalePage, SystemMetricsPopup, SystemPerformance, MetricGraph, ApplicationCatalog, FilterField                                                  | `desktop`                |
| `dock`           | Dock and Dock\*, AppIcon, IconAccent, LaunchFeedback                                                                                                                                                                                                                                                                            | `desktop`                |
| `notifications`  | NotificationState, NotificationStack, NotificationSurface, NotificationHistoryPopup, ShellNotifications, ShellNotice, SessionActivity (idle state that keeps notifications while away)                                                                                                                                          | `desktop`                |
| `osd`            | OsdSurface, removed (OsdCard, OsdState and SessionOsd stay for the lock screen's copy until `lock` is ported)                                                                                                                                                                                                                   | `desktop`, `lock`        |
| `search`         | SearchOverlay, SearchHost, SearchShell, SearchResult, SearchPreview, SearchSocket, SearchLaunchEffect, SearchGroups.js, Preview\*, DocumentPreviewRequest                                                                                                                                                                       | `popouts`                |
| `switcher`       | WindowSwitcher, SwitcherHost, SwitcherShell                                                                                                                                                                                                                                                                                     | `popouts`                |
| `lock`           | LockShell, LockAuthentication, SessionScreen, StatusBar (the lock screen's bar), `auth/` (its AuthCard uses SessionLink for "Try again")                                                                                                                                                                                        | `lock`                   |
| `sidebar`        | TerminalSidebar, Sidebar\*, NotesContextMenu, NotesSlashMenu                                                                                                                                                                                                                                                                    | `desktop`                |
| `capture`        | CaptureShell, CaptureTool, CaptureHost, CaptureOptions, CaptureOptionRow, CaptureRegionMarker, RecordingRegion                                                                                                                                                                                                                  | `popouts`                |
| `emoji`          | EmojiPicker, EmojiHost, EmojiShell                                                                                                                                                                                                                                                                                              | `popouts`                |
| `window-tools`   | SnapAssist, WindowMenu, WorkspaceChangeSurface, NotRespondingDialog, ShellDialog, IdentifySurface, PadHelpSurface, FirstLoginIntro                                                                                                                                                                                              | `desktop`, `popouts`     |
| `greeter`        | GreeterShell, Greeter\*, Kiosk\*, Bsm\*, SessionRow and SessionLink (used by the greeter screen and the bsm power menu)                                                                                                                                                                                                         | `greeter` (OS image)     |
| `installer`      | `distro/installer/shell/*.qml` (InstallerShell and its pages), on the same Quickshell runtime; it also uses SessionRow and SessionSlider                                                                                                                                                                                        | installer (OS image)     |

The table is the starting map; each surface's agent reads its QML in full and corrects the table.

## Testing

- Components: every `bingux_ui::desktop` component has `embed` tests (render at 1x and 2x, both schemes, scripted
  pointer and keyboard input, settle, compare with a stored image) and passes the bingux-ui checks of
  `CONTRIBUTING.md` (taxonomy, layout, overflow, focus ring, tooltip, pixel, state and motion checks).
- Plugin contract: each plugin's surface library runs in-process against Gnoblin's test compositor
  (`gnoblin-testkit`), with fake services, and its tests assert what pixels cannot show: reserved space, bands,
  effects, keyboard focus and grabs released when a popup closes, accessible labels, and no `pixels` writes while
  idle. These tests do not cross the program-plugin process boundary; the session tests below do.
- Sessions (target): `make test-desktop` will start Gnoblin on its headless backend with the Bingux plugins enabled
  in `config.kdl`, a private D-Bus bus with fake system services, the virtual keyboard and pointer for input, and
  screencopy for frames. Each plugin gets scenarios in `tests/desktop/session/`, including output hot-plug,
  fractional scale and a plugin crash and restart. Today the harness in `tests/desktop` starts an older Gnoblin
  through `init.lua` and the Quickshell shell, so it tests only the Quickshell shell; moving it to the plugin
  start-up is part of the foundation work.
- Parity: for each surface, the same scenario runs against the Quickshell shell and against the plugin, and the
  screenshots are compared side by side with a tolerance. A surface passes parity when the differences left are
  listed and accepted in the surface's test file.

## Decisions

- Plugin boundaries follow surfaces: each surface in the table that runs in the desktop session is its own Gnoblin
  plugin with its own `config.kdl` block. A plugin's surface code is a library, so a plugin crate is a thin entry
  point. `greeter` and `installer` are the exception: they are bingux-ui Wayland clients, not plugins (see below).
- Plugins are program plugins (their own process), so a slow paint or a crash in a surface never stalls or ends the
  compositor. A surface that needs a compositor-thread hook (the switcher's input filter for the Alt release, a
  dialog provider) gets a small native plugin for that hook alone, which forwards to its program plugin.
- Surfaces share state through Gnoblin services (notifications, audio, media, battery, privacy), Bingux
  preferences and plugin events (`emit_event`, `on_event`), as the Quickshell processes do over IPC today.
- One plugin asks another to show a panel with plugin events, not by reaching into it. A control that owns no panel (the
  top bar's bell, Control Centre pill and search button) emits `bingux.panel.request` with the panel's name
  (`notifications`, `controls`, `search`), an action (`toggle`, `open`, `close`), the rectangle of the control in global
  logical pixels and the output's connector; the plugin that owns the panel opens it under that rectangle. A plugin whose
  panel opened emits `bingux.panel.opened` with the panel's name, and every other plugin closes the popups it holds (the
  old `closePanelsExcept`); `bingux.panel.closed` says it closed, so the control drops its selected look. State a control
  shows comes the same way: the notifications plugin emits `bingux.notifications.count` (the history's size) and
  `bingux.notifications.archived` (a toast was archived). The arguments are booleans, numbers and text only.
- A popup is a second embed root in the same process, opened through bingux-ui's popup backend: it shares reactive
  state with its surface, draws into its own tight buffer node, and closes on an outside click or Escape. Menus,
  submenus and popovers keep the behaviour they have in apps.
- Motion that moves a whole surface (the bar sliding in, popups and the OSD opening and closing, notifications
  sliding and re-flowing, the wallpaper zoom and cross-fade, the dock hiding) is a compositor-side timed property
  with the QML curve sampled. Motion inside a surface (hover, switches, sliders, rolling numbers, calendar pages) is
  repainted.
- Buffers stay tight to the card they draw. Corners, shadows, borders and backdrop blur are node effects, so hit
  tests stay on the card and blur works on the GPU. When the renderer lacks `program` effects, surfaces use the
  flat palette, as the QML does in software mode.
- A surface that must cover a whole output (the wallpaper, full-screen overlays) splits its picture into tiles,
  each its own `buffer` node, when one picture would pass Gnoblin's limits (32 MiB of pixels or 8192 pixels on a
  side): a 5K output at scale 1, or 4K at scale 2, needs several tiles. Tiles are drawn at full resolution; nothing
  is downscaled. Parity is checked at scale 1, 1.25, 1.5 and 2.
- Outputs follow the QML: the wallpaper (and its desktop menu) and the OSD are on every output (the OSD card shows
  on each output its request names); the top bar, the dock and the surfaces anchored to them (control centre,
  calendar, notifications) are on one output only, the one the QML bar picks. The host supports both, and each
  plugin's surface spec says which it uses. Showing the bar and dock on every output is a separate feature, not part
  of the port.
- Plugins talk to each other with exports and events (`g.call_export`, `emit_event` and `on_event`), never with a private
  channel. A panel that a bar control opens is asked for with the event `bingux.panel.request` (the panel's name,
  `toggle`, `open` or `close`, the control's rectangle in global logical pixels and the output's connector); a panel that
  opened or closed says so with `bingux.panel.opened` and `bingux.panel.closed` (its name), and every other panel closes on
  `opened`. A plugin that owns a number the bar shows emits it as an event (`bingux.notifications.count`, `.archived`) and
  exports an action for shortcuts (`notifications::history`, `notifications::dnd`). `design/surfaces/notifications.md` has
  the exact lists.
- A card that floats over the desktop (a toast) is a free card of the host: its own node, with no click catcher under it,
  moved and animated by id. A menu is a popup with a catcher.
- A pointer press that starts a drag keeps the pointer for the node that took it, so the drag goes on outside the node
  (`Handle::grab_pointer` for a surface's node, `Handle::grab_popup_pointer` for a popup's, `Handle::release_pointer` to give
  it back): the content hears the motion and the release in its own coordinates, which then lie outside it. One grab at a
  time on the seat. The dock's tiles use the first, an app carried out of a folder's card the second.
- Every surface follows the desktop's colour scheme and accent live, as `Theme.qml` does, and a plugin does nothing for it.
  `bingux-shell-host`'s `follow` (started by `start`) reads the two keys at start-up and again each time
  `gsettings monitor org.gnome.desktop.interface`, the portal or `bingux.toml` says one may have changed (listeners
  sleep, nothing polls), settles them like any bingux-ui window (a `BINGUX_COLOR_SCHEME` or `BINGUX_ACCENT` pin wins),
  and wakes the shell; each embed root, a surface's or a popup's, takes the new scheme and accent on its next tick, and a
  root made later starts with them. Only the scheme and accent are followed: `Theme.qml` follows nothing else of GNOME
  (its reduced motion is `BINGUX_REDUCED_MOTION` or software rendering, fixed for the run, and it has no text scale). The
  desktop's surfaces are dark in every scheme and the scheme changes only the accent (`desktop_scope`).
- Every embed root, a surface's, a card's or a popup's, is drawn at the desktop's regular density with a mouse, whatever its
  width: a 220 px menu card is not a phone, so its 14 px text stays 14 px. `EmbedRoot` pins it once for the root and for the
  popups that grow from it; a plugin adds no scope for it (`desktop_scope` and `flat_desktop_scope` are for the palette).
- A plugin writes `pixels` only when a frame changed: the embed host compares tiles with the last frame and sends
  their damage.
- Plugins depend on Gnoblin's SDK crate, `gnoblin`, by git revision.
- The greeter runs under the OS session manager's compositor, and the OS installer runs in its own session; neither
  runs under the desktop's Gnoblin. Both become bingux-ui Wayland clients in a later stage, and the Quickshell
  runtime (`shell/runtime`, `shell/quickshell-patches`) is removed only after both have moved. The sidebar terminal
  uses Freya's terminal through bingux-ui. QML shell extensions are not ported; Gnoblin plugins take their place.

## Notifications

The notifications plugin owns the history. A plugin that shows what is in it (the dock's badges and its menu cards) reads it
through one export and one event, never from `history.json`, and acts on a card of it through two more exports.

- **Export `bingux.notifications.apps`** takes no arguments and answers one JSON text. Ask it with `Host::call_export`: a
  plugin that starts after the notifications plugin asks once when it starts, and events are not replayed to late
  subscribers.
- **Event `bingux.notifications.changed`** takes no arguments. It is emitted after every change of what the export would
  answer: a notification arrives or replaces another, is dismissed or closed by its sender, is cleared, or the history is
  restored. A change that leaves the answer as it was (a toast going to the history, an expiry that keeps the card) emits
  nothing. The plugin emits it once more right after it registered the export, for a reader that asked before the export
  existed. A reader calls the export again on each one.
- **Export `bingux.notifications.dismiss`** takes a card's `id` (a number, or the text of one) and dismisses that card as
  the card's close button does: the sender is told, the card leaves the history, and `bingux.notifications.changed` is
  emitted. The export answers the text `ok`, or `no card <id>` when the history holds no card with that id (a card that has
  just been dismissed included).
- **Export `bingux.notifications.invoke`** takes a card's `id` and an action: the `key` of one of the card's `actions`, or
  `default` for a click on the card. A button's key is passed to the sender, which must still hold the notification. The
  `default` action raises a window of the card's application, or starts the application, and calls the sender's own default
  action, as a click on a toast does. The export answers `ok`, or `card <id> cannot do <action>` for an unknown card, for a
  `default` that does nothing (no window, no application and no default action), and for a button of a card the sender no
  longer holds (a card restored from an earlier session).

```json
{
    "version": 1,
    "groups": [
        {
            "desktop_entry": "org.example.Mail",
            "app_name": "Mail",
            "unread": 3,
            "latest": [
                {
                    "id": 41,
                    "summary": "Re: lunch",
                    "body": "Sure, 1pm.",
                    "icon": "mail-unread",
                    "time_ms": 1766300000000,
                    "app_name": "Mail",
                    "time": "13:06",
                    "time_spoken": "Sat 20 Dec, 13:06",
                    "image": null,
                    "large_image": false,
                    "actions": [{ "key": "reply", "label": "Reply" }],
                    "clickable": true
                }
            ]
        }
    ]
}
```

- One group for each distinct (`desktop_entry`, `app_name`) pair among the cards of the history. Both are the sender's own
  strings, not normalised; `desktop_entry` is `""` when the sender gave none and `app_name` is `""` when it gave none. The
  reader matches a tile by desktop entry first, then by exactly the application's name, and adds up the `unread` of every
  group that matches.
- `unread` is the number of cards of the group in the history (every card counts, as the QML's `allEntries` does).
- `latest` holds at most 5 cards of the group, newest first: `id` (the notification service's id while it holds the
  notification; a card restored from an earlier session has a number of at least 2^32 made from its key, the same for the
  card's life), `summary` and `body` as plain text as stored (no markup), `icon` (an icon name, an absolute path or `""`)
  and `time_ms` (Unix milliseconds). The rest is what the card of the dock's menu draws: `app_name` (the header: the sender's
  name, else its desktop entry), `time` (`HH:mm` in local time) and `time_spoken` (what a screen reader says), `image` (a file
  or `null`) and `large_image` (drawn wide under the text), `actions` (the sender's buttons as `key` and `label`, without its
  default action) and `clickable` (a click on the card does something, so the `default` action of `invoke` is offered).
- Groups are ordered by their newest card, newest first. An empty history answers `{"version":1,"groups":[]}`.
- A reader ignores keys it does not know. The plugin adds keys under the same `version` and raises it before it removes or
  retypes one.

The history centre is open (`notifications::history status` says `"open":true`) only once its popup is made and has the
keyboard, so a key sent after the status says open is heard; a request to open it is served in the host's next turn.
