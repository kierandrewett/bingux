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
- Every surface follows the desktop's colour scheme and accent live, as `Theme.qml` does, and a plugin does nothing for it.
  `bingux-shell-host`'s `follow` (started by `start`) reads the two keys at start-up and again each time
  `gsettings monitor org.gnome.desktop.interface`, the portal or `bingux.toml` says one may have changed (listeners
  sleep, nothing polls), settles them like any bingux-ui window (a `BINGUX_COLOR_SCHEME` or `BINGUX_ACCENT` pin wins),
  and wakes the shell; each embed root, a surface's or a popup's, takes the new scheme and accent on its next tick, and a
  root made later starts with them. Only the scheme and accent are followed: `Theme.qml` follows nothing else of GNOME
  (its reduced motion is `BINGUX_REDUCED_MOTION` or software rendering, fixed for the run, and it has no text scale). The
  desktop's surfaces are dark in every scheme and the scheme changes only the accent (`desktop_scope`).
- A plugin writes `pixels` only when a frame changed: the embed host compares tiles with the last frame and sends
  their damage.
- Plugins depend on Gnoblin's SDK crate, `gnoblin`, by git revision.
- The greeter runs under the OS session manager's compositor, and the OS installer runs in its own session; neither
  runs under the desktop's Gnoblin. Both become bingux-ui Wayland clients in a later stage, and the Quickshell
  runtime (`shell/runtime`, `shell/quickshell-patches`) is removed only after both have moved. The sidebar terminal
  uses Freya's terminal through bingux-ui. QML shell extensions are not ported; Gnoblin plugins take their place.
