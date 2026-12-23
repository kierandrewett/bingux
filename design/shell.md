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
- A popup cannot outlive the root that opened it. A popup's root reads the opener's tokens and state, which go with the opener's
  root, so the embed layer (not each plugin) keeps the rule in whatever order roots and cards are dropped: a panel closes its
  popup when its root is dropped, a popup root whose opener is gone takes no input and draws nothing while its card fades out in
  the host, and the events the host sends an opener about a popup stop once the opener is gone (`docs/bingux-ui.md`, "Popups").
- A write is a request. A popup takes the keyboard by writing the seat's `focus`, which waits behind the transaction in flight and
  may be refused, so the compositor holds it some frames after the host wrote it, and a key sent in between goes to whatever had
  the keyboard before and is lost. The host tells the opener the popup has the keyboard (`Hooks::on_keyboard`) only once the
  compositor has answered the write and the seat's focus is the popup's node (`Stage::when_answered`), and it writes the focus
  again, up to three times, when the answer says the compositor did not keep it. An opener whose popup must hear the next key
  (the notification history reports itself open by it) uses `on_keyboard`, not `on_open`.

## Crates

| Crate or folder                    | Holds                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| ---------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `crates/ui` (`bingux-ui`)          | The `embed` feature: a bingux-ui root rendered into a caller-owned RGBA buffer with forwarded input, tile damage and a next-frame time, no window; the popup backend as a trait a host provides; the element and hook re-exports a plugin needs so it never names Freya. The `desktop` components the shell is built from (bar controls, pills, popup cards, notification and OSD cards, dock tiles), with taxonomy entries. `winit` becomes a default feature, so apps keep working.                                                                                                                                                                                                      |
| `shell/host` (`bingux-shell-host`) | A surface on Gnoblin: one `buffer` node per output in its band, reserved space, popups as their own buffer nodes, each in a frame group whose middle is the card's top edge (so one scale track grows a card about its top edge), over an outside-click catcher, a content mounted on a node under any node of the tree (`Handle::mount`: a window's titlebar), input from `NodeEvent`, cursor shape, node effects for corners, shadows, borders and backdrop blur, compositor-side motion, the native plugin's turn loop with its time budget, and the threads that end with the plugin's generation (`Worker`). It depends on `gnoblin` and on `bingux-ui` with `embed`, never on Freya. |
| `crates/system` (`bingux-system`)  | System backends shared by Settings and the shell (network, VPN, Bluetooth, sound, power, display, brightness), moved out of `apps/settings` so the two cannot drift.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| `crates/sni`                       | The system tray: StatusNotifierItem host and `com.canonical.dbusmenu`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| `shell/plugins/<surface>`          | One Gnoblin plugin per surface. A plugin wires services to `desktop` components and a surface; it holds no styling of its own. One Cargo workspace at `shell/Cargo.toml` holds the host and the plugins.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |

## Surfaces

| Plugin           | Reference QML (`shell/bingux`)                                                                                                                                                                                                                                                                                                  | Quickshell process today              |
| ---------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------- |
| `wallpaper`      | Wallpaper, WallpaperShell, DesktopMenu                                                                                                                                                                                                                                                                                          | `wallpaper`                           |
| `top-bar`        | `shell.qml` top bar, Bar\*, Pill, Tray, TrayMenu, SystemIndicators, StatusIndicator, NotificationIndicator, PrivacyIndicators, RecordingIndicator, BatteryStatus, WorkspaceWidget, InputSourceSelector, SystemMetrics, MediaControls, BarTooltip, CalendarPopup and Calendar\*, ApplicationLauncher (the calendar's app button) | `desktop`                             |
| `control-centre` | ControlCentre and ControlCentre\*, ControlRow, ControlSwitch, ControlGroupPreview, SessionPower (the power options page), HardwareDetails, ProcessorDetails, ServicesPanel, TailscalePage, SystemMetricsPopup, SystemPerformance, MetricGraph, ApplicationCatalog, FilterField                                                  | `desktop`                             |
| `dock`           | Dock and Dock\*, AppIcon, IconAccent, LaunchFeedback                                                                                                                                                                                                                                                                            | `desktop`                             |
| `notifications`  | NotificationState, NotificationStack, NotificationSurface, NotificationHistoryPopup, ShellNotifications, ShellNotice, SessionActivity (idle state that keeps notifications while away)                                                                                                                                          | `desktop`                             |
| `osd`            | OsdSurface, OsdCard, OsdState and SessionOsd, all removed (the lock screen's copy is `session_osd` of `bingux_ui::desktop`)                                                                                                                                                                                                     | `desktop`, `lock`                     |
| `search`         | SearchOverlay, SearchHost, SearchShell, SearchResult, SearchPreview, SearchSocket, SearchLaunchEffect, SearchGroups.js, Preview\*, DocumentPreviewRequest                                                                                                                                                                       | `popouts`                             |
| `switcher`       | WindowSwitcher, SwitcherHost, SwitcherShell                                                                                                                                                                                                                                                                                     | `popouts`                             |
| `lock`           | LockShell, LockAuthentication, SessionScreen, all removed; `StatusBar` (the lock screen's bar) and `auth/` stay for the desktop and the bsm greeter; it is a client, `shell/lock`, not a plugin: see "Decisions"                                                                                                                | `lock`                                |
| `sidebar`        | TerminalSidebar, Sidebar\*, NotesContextMenu, NotesSlashMenu                                                                                                                                                                                                                                                                    | `desktop`                             |
| `capture`        | CaptureShell, CaptureTool, CaptureHost, CaptureOptions, CaptureOptionRow, CaptureRegionMarker, RecordingRegion                                                                                                                                                                                                                  | `popouts`                             |
| `emoji`          | EmojiPicker, EmojiHost, EmojiShell                                                                                                                                                                                                                                                                                              | `popouts`                             |
| `window-tools`   | SnapAssist, WindowMenu, WorkspaceChangeSurface, NotRespondingDialog, ShellDialog, IdentifySurface, PadHelpSurface, FirstLoginIntro                                                                                                                                                                                              | `desktop`, `popouts`                  |
| `window-frames`  | none in `shell/bingux`: Gnoblin's bundled `window-frames` plugin is the reference for behaviour, and the header bar of bingux-ui (`crates/ui/src/shell/window.rs`), mounted live in an embed root for each window, for the look. The GTK helper `helpers/frame` it replaces is removed                                          | none (the compositor's plugin thread) |
| `greeter`        | GreeterShell, Greeter\*, Kiosk\*, Bsm\*, SessionRow and SessionLink (used by the greeter screen and the bsm power menu)                                                                                                                                                                                                         | `greeter` (OS image)                  |
| `installer`      | `distro/installer/shell/*.qml` (InstallerShell and its pages), on the same Quickshell runtime; it also uses SessionRow and SessionSlider                                                                                                                                                                                        | installer (OS image)                  |

The table is the starting map; each surface's agent reads its QML in full and corrects the table.

## Testing

- Components: every `bingux_ui::desktop` component has `embed` tests (render at 1x and 2x, both schemes, scripted
  pointer and keyboard input, settle, compare with a stored image) and passes the bingux-ui checks of
  `CONTRIBUTING.md` (taxonomy, layout, overflow, focus ring, tooltip, pixel, state and motion checks).
- Plugin contract: each plugin's surface library runs in-process against Gnoblin's test compositor
  (`gnoblin-testkit`), with fake services, and its tests assert what pixels cannot show: reserved space, bands,
  effects, keyboard focus and grabs released when a popup closes, accessible labels, and no `pixels` writes while
  idle. They run the plugin's code, not the library the compositor loads; the session tests below load the library.
- Sessions (target): `make test-desktop` will start Gnoblin on its headless backend with the Bingux plugins enabled
  in `config.kdl`, a private D-Bus bus with fake system services, the virtual keyboard and pointer for input, and
  screencopy for frames. Each plugin gets scenarios in `tests/desktop/session/`, including output hot-plug,
  fractional scale, a panic in a plugin, and a reload of a plugin. Today the harness in `tests/desktop` starts an older Gnoblin
  through `init.lua` and the Quickshell shell, so it tests only the Quickshell shell; moving it to the plugin
  start-up is part of the foundation work.
- Parity: for each surface, the same scenario runs against the Quickshell shell and against the plugin, and the
  screenshots are compared side by side with a tolerance. A surface passes parity when the differences left are
  listed and accepted in the surface's test file.

## Decisions

- Plugin boundaries follow surfaces: each surface in the table that runs in the desktop session is its own Gnoblin
  plugin with its own `config.kdl` block. A plugin's surface code is a library that is also its own `cdylib`: the crate
  builds as `["cdylib", "rlib"]` and its `lib.rs` holds the `#[gnoblin::main]` entry. `greeter`, `installer` and `lock` are
  the exceptions: they are bingux-ui Wayland clients, not plugins (see below).
- Plugins are native plugins: libraries the compositor loads into its own process ("Native plugins" below). A surface that
  needs a compositor-thread hook (the switcher's input filter for the Alt release, a dialog provider) has it in the same plugin;
  there is no forwarding plugin. What stays a program, and why, is listed in "Native plugins".
- Surfaces share state through Gnoblin services (notifications, audio, media, battery, privacy), Bingux
  preferences and plugin events (`emit_event`, `on_event`), as the Quickshell processes do over IPC today.
- Plugins talk to each other with exports and events (`g.call_export`, `emit_event` and `on_event`), never with a private
  channel or by reaching into one another. A control that owns no panel (the
  top bar's bell, Control Centre pill and search button) emits `bingux.panel.request` with the panel's name
  (`notifications`, `controls`, `search`), an action (`toggle`, `open`, `close`), the rectangle of the control in global
  logical pixels and the output's connector; the plugin that owns the panel opens it under that rectangle. A plugin whose
  panel opened emits `bingux.panel.opened` with the panel's name, and every other plugin closes the popups it holds (the
  old `closePanelsExcept`); `bingux.panel.closed` says it closed, so the control drops its selected look. The names are
  `search`, `notifications`, `calendar`, `metrics`, `keyboard`, `overflow`, `tray`, `controls`, `switcher` (the window strip)
  and `window-menu`. The contract is one module, `bingux_shell_host::panels`: `opened` and `closed` say it, `listen` calls
  a plugin's closure for each name that is not its own, and a content that cannot be reached from an event handler takes a
  `Dismissal` and looks at it in its next turn (a bingux-ui menu is put away with `EmbedPopups::dismiss_all`, which tells its
  opener as an outside click does). A plugin that holds a popup closes it on `opened` of another panel: the dock (its menus,
  folder card and tooltip), the wallpaper's desktop menu, the window menu, the switcher's strip, search and the notification
  history. State a control
  shows comes the same way: the notifications plugin emits `bingux.notifications.count` (the history's size) and
  `bingux.notifications.archived` (a toast was archived), and exports actions for shortcuts (`notifications::history`,
  `notifications::dnd`; `design/surfaces/notifications.md` has the exact lists). The arguments are booleans, numbers and
  text only. Where the dock's top edge is comes the same way: the dock exports `bingux.dock.edge` and emits `bingux.dock.edge-changed`
  (`bingux_shell_host::dock_edge`; `design/surfaces/dock.md`, "Geometry"), and the OSD, search, the control centre and the notification
  centre follow it, so none of them holds a number for the dock's room.
- A popup is a second embed root in the same process, opened through bingux-ui's popup backend: it shares reactive
  state with its surface, draws into its own tight buffer node, and closes on an outside click or Escape. Menus,
  submenus and popovers keep the behaviour they have in apps.
- Motion that moves a whole surface (the bar sliding in, popups and the OSD opening and closing, notifications
  sliding and re-flowing, the wallpaper zoom and cross-fade, the dock hiding) is a compositor-side timed property
  with the QML curve sampled. Motion inside a surface (hover, switches, sliders, rolling numbers, calendar pages) is
  repainted.
- Buffers stay tight to the card they draw. Corners, shadows, borders and backdrop blur are node effects, so hit
  tests stay on the card and blur works on the GPU. When the renderer lacks `program` effects, surfaces use the
  flat palette, as the QML does in software mode. A shadow that comes from a token (`POPUP_SHADOW`) goes to the compositor
  through one conversion, `bingux_shell_host::embed::token_shadow` (opacity x 0.83, blur x 1.36, spread lowered by 0.59 x blur:
  Qt's `RectangularShadow` casts from a rectangle shrunk by 0.8 x blur and falls off as a squared smoothstep over 2.1 x blur, the node
  shadow from the rectangle grown by the spread as a plain smoothstep; the constants are fitted to Qt's profile, which a test holds),
  which `chrome_look` applies to every card built from a popup chrome.
- A surface that must cover a whole output (the wallpaper, full-screen overlays) splits its picture into tiles,
  each its own `buffer` node, when one picture would pass Gnoblin's limits (32 MiB of pixels or 8192 pixels on a
  side): a 5K output at scale 1, or 4K at scale 2, needs several tiles. Tiles are drawn at full resolution; nothing
  is downscaled. Parity is checked at scale 1, 1.25, 1.5 and 2.
- Outputs follow the QML: the wallpaper (and its desktop menu) and the OSD are on every output (the OSD card shows
  on each output its request names); the top bar, the dock and the surfaces anchored to them (control centre,
  calendar, notifications) are on one output only, the one the QML bar picks. The host supports both, and each
  plugin's surface spec says which it uses. Showing the bar and dock on every output is a separate feature, not part
  of the port.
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
- A card's node effects (corners, outlines, shadow, blur) are a function of the appearance and of what the renderer draws, not a
  value a plugin computes once: `EmbedPopups::new` takes `Fn(&Appearance, &Caps) -> Look`, and a content that sits in a node of its own
  (an OSD card, a toast, a free card, a strip, the search card) calls `EmbedContent::follow_look`. The content works the look out for
  the first node (`EmbedContent::look` for a popup's spec) and again, in the turn that gives its root the new scheme or accent, whenever
  the look has changed. Reduced motion from a flat renderer goes through `EmbedContent::set_reduced_motion`, which keeps the followed
  scheme and accent. No plugin keeps its own copy of a start-up appearance to draw a look from. Today a card's look is the same in every
  scheme and accent (`Theme.qml` has one set of surfaces), so no pixel shows it; the look is a function so that one that does
  depend on them (an accent edge, a contrast mode that is followed live) follows like the content does.
- Every embed root, a surface's, a card's or a popup's, is drawn at the desktop's regular density with a mouse, whatever its
  width: a 220 px menu card is not a phone, so its 14 px text stays 14 px. `EmbedRoot` pins it once for the root and for the
  popups that grow from it; a plugin adds no scope for it (`desktop_scope` and `flat_desktop_scope` are for the palette).
- A plugin writes `pixels` only when a frame changed: the embed host compares tiles with the last frame and sends
  their damage.
- A picture's damage is what changed since the last picture the compositor _answered_, not since the last one written. The
  compositor keeps one write of a property per transaction, the last, so two pictures of a node that leave together arrive as the
  second alone, whole in rows and partial in damage, and the software renderer repaints only damage. The host therefore asks to be
  told when each turn's pictures are answered (`Stage::when_answered`) and each picture names the damage of every earlier one that
  is still waiting.
- Plugins depend on Gnoblin's SDK crate, `gnoblin`, by git revision.
- The lock is a client, `shell/lock`, built on `bingux_ui::session_lock`, the general path that draws a bingux-ui root into
  the `ext-session-lock-v1` surface of each output. Gnoblin's own lock model has the plugin that draws the screen hand a typed
  password to the compositor, which checks it against a fixed PAM service and answers yes or no. That cannot carry what the
  Bingux lock does: the prompts a PAM stack writes (a password change, a one-time code with echo, a message such as an account
  lock), a second fingerprint conversation beside the password one, and the stack's own limit of tries. The client owns the
  PAM conversation, so a typed password never leaves the process that checks it, and the compositor keeps what only it can:
  covering every output, stopping other input, refusing capture and staying locked when the client ends. The unlock waits for
  the exit motion and for the sync that proves the compositor processed it. `lock-screen false` turns Gnoblin's bundled lock
  screen off so that the client is the one that draws.
- The greeter runs under the OS session manager's compositor, and the OS installer runs in its own session; neither
  runs under the desktop's Gnoblin. Both become bingux-ui Wayland clients in a later stage, and the Quickshell
  runtime (`shell/runtime`, `shell/quickshell-patches`) is removed only after both have moved. The sidebar terminal
  uses Freya's terminal through bingux-ui. QML shell extensions are not ported; Gnoblin plugins take their place.

## Native plugins

Every surface plugin is a library loaded into the compositor's process (a `cdylib`), not a program. The same `gnoblin` crate
and `#[gnoblin::main]` serve both kinds; the Bingux workspace builds `gnoblin` without `program`. `bingux-shell-host` is linked
into each plugin library (one copy each, nothing shared between plugins but the compositor's own libraries) and `start` runs inside
the plugin's generation.

**Where painting runs.** On the plugin thread, which every native plugin shares. `tests/desktop/shell-turns.py` measured each
turn of the five plugins on `feat` together in one session (release build, software renderer, scales 1 and 2; the machine was
at four times its cores in load, so CPU times are inflated):

| Turn                                         | Thread CPU time                         |
| -------------------------------------------- | --------------------------------------- |
| OSD card, a repaint (layout, paint, write)   | 1.0 to 1.5 ms (write 0.03 to 0.1)       |
| Switcher strip, a repaint                    | 0.8 to 1.9 ms (write 0.06 to 0.3)       |
| Notification toast, a repaint                | 0.5 to 0.8 ms render, 0.05 to 0.2 write |
| A toast arriving (its root is built)         | 6 to 8 ms                               |
| First card of the OSD (root built)           | 17 to 21 ms, once                       |
| First window menu or dialog (root built)     | 9 to 41 ms, once for each kind          |
| Wallpaper picture write at 1080p, 4K         | 7 ms, 30 ms (51 ms for the cross-fade)  |
| All five busy at once (OSD, toasts, Alt+Tab) | plugin thread busy 0.7 to 1.2%          |

Steady painting is far under a frame, so no plugin gets a render thread: a bingux-ui root is not `Send`, the picture copy has
to happen on the plugin thread anyway, and a proxy for the tree calls would be a second implementation of `Stage` for a problem
the numbers do not show. The rules instead:

- A turn of a plugin takes at most 5 ms of CPU time, not counting picture writes (`timing::BUDGET`, 30% of a 60 Hz frame). A turn
  over it logs `shell: slow turn` with where the time went, and the session tests fail on one.
- A picture write has a budget of its own, because `Node::set_pixels` copies and encodes the _whole_ picture whatever its damage
  (measured 3.5 ms of CPU for each million pixels): 6 ms for each million pixels plus 1 ms (`timing::WRITE_MS_PER_MPX`). A slower
  write logs `shell: slow write`, and the session tests fail on one. Gnoblin PR 881 (open, not in the pin) uploads only damaged
  rectangles in the renderer; it does not change `set_pixels` on the plugin side, so the pacing below stays. The compositor side
  improves when the pin moves past it.
- A turn paints what fits in 3 ms and 2.2 million pixels of pictures, and leaves the rest owed to the next turn. A picture over the
  tile size cannot be paced, so a cover surface (the wallpaper) is cut into tiles of at most 2048 by 1080 pixels: 1080p is one
  tile, 4K four, 5K nine. A new picture of a cover is revealed only after every tile has drawn it, so no frame shows tiles of two
  pictures (`shell/plugins/wallpaper/tests/contract.rs`: `a_change_that_takes_several_turns_to_write_fades_in_only_when_every_tile_shows_the_new_picture`).
- Work that waits (decoding a picture, reading a preference file, looking up an application, a child process) runs on threads of the
  plugin's own, whose answers come back through `g.host().poster()`.
- Known items over the budget, with where the time goes (the host splits a turn into `events`, `reconcile`, `deadlines`, `requests`,
  render with layout, paint and comparison, and the picture write; the numbers are from `shell-turns.py` on a busy machine):
    - First roots (the first OSD card, window menu, toast and switcher strip) cost 10 to 20 ms of CPU each, and now 1 to 6 ms
      (`docs/desktop-testing.md`, "First roots"). The cost was a text measurement that named families a label never draws
      with, so the first measurement of each style asked fontconfig for four fonts the system does not have, and the interface
      font's typefaces, which the plugin thread decoded itself in `prepare_thread` (60 ms). Measurement now uses the labels' own
      families, the typefaces are made on the warm-up thread and only registered by the plugin thread, and a turn that has used
      its 3 ms slice by the time a pane has ticked leaves that pane's first frame to the next turn.
    - A plugin's entry is held to the same 5 ms (`timed_entry`). The dock's took 0.85 s of CPU time (measured by `dock-laps entry`:
      0.85 s of it in the first root, built inside the entry before the warm-up thread had finished the process's fonts). Its pill
      is now a `LazyDock` that makes the root on the first turn after `prepare_thread` says the fonts are ready, and shows nothing
      until then; the model, the renderer's caps and the output are known at once.
    - The sidebar's terminal (`bingux_ui::terminal`, the only plugin that links it) resolved its four faces and measured its cell in
      the first two turns of the panel: the view's first build took 37 to 60 ms of CPU (93 to 130 ms of wall time) and its first
      picture 66 to 105 ms, on a busy machine, software and GLES. The warm-up thread now makes the faces and the cell metrics in the
      engine the plugin thread takes (`terminal::warm_fonts`, called from `warm_latin` in a build that has the `terminal` feature):
      the build is 3 ms and the first picture 4 ms of CPU on software; on GLES the two share one turn of 34 ms (60 and 66 ms in two
      turns before). That turn's 34 ms is wall time. Measured again, one panel opened in a fresh session at a time, on a build box at
      three to five times its cores in load: the turn that opens the sidebar on its default panel is 5.4 to 6.4 ms of CPU on software
      (13.9 ms in one noisy run) and 5.5 to 8.8 ms on GLES, of which 1.4 to 3.4 ms (software) and 2.2 to 4.5 ms (GLES) is the picture
      write, which the budget does not count: 2.9 to 4.5 ms against the 5 ms. `other_us` is the turn's wall time less the parts the
      split names, so on a loaded machine it is the time the thread sat runnable in the run queue (one turn of 94 ms had 5.3 ms of CPU
      and 89 ms of `runnable_wait_us`), not CPU; and the host's per-call split of a turn named only the picture write as a call of
      more than 0.3 ms. What is over the budget is the first picture of a panel on a cold process, one turn each: the Calendar's is
      7 to 28 ms of CPU without the write and the System panel's 6 to 31 ms, on both renderers, logged as `shell: slow turn` (and as
      `shell: slow callback` when the thread also waited 100 ms for a CPU). The plugin's own work when a panel is first shown is
      small: starting the monitor's workers (`Panes::ensure`) is 0.2 to 0.6 ms of CPU, and the drain that
      runs when a worker wakes the shell took under 0.5 ms of CPU in each of 36 cold opens.
    - The plugin thread never waits for the warm-up thread, and never does its work. Everything the warm-up makes (the font files and
      family names, the typefaces, fontconfig, the localiser) takes a child process (`fc-list`, `fc-match`) and disk reads, which on a
      loaded machine with a cold page cache are seconds of waiting (measured: the warm-up thread takes 6 to 9 s of wall time and 0.16 s
      of CPU there). The host announces the warm-up before it starts it (`bingux_ui::embed::expect_warm_up`), and a root mounted
      before it ends has built nothing: it draws nothing, asks for no frame, keeps the input it is given, and the end of the warm-up
      wakes it (`Core::fonts_ready`), when it takes its text engine, builds its tree and replays the input. Where a root used to make
      the fonts itself on the plugin thread, the compositor struck the callback (`post ran past its 2s budget`: 2.6 to 13.6 s in 12 of
      12 runs with a cold cache, a loaded disk and four busy loops, none in 12 runs after). The text engine itself (the font collection with
      the interface font registered in it, and the paragraph and shaping caches that laying out every size and weight of the desktop's
      text, and the digits of a calendar, fills) is made by the warm-up thread and handed to the first thread that asks
      (`complete_shared_fonts`): taking it costs a pointer, so no turn of a plugin builds fonts. When the thread completed the engine
      itself, the first root's turn carried `root_fonts_us=39485` and the toasts of the notifications plugin went from 8 ms of CPU to 36.
      Text a plugin measures outside a root (a list that cuts its paths to the room they have, in the plugin's own turn) is laid out in
      that engine and remembered (`controls::path_label::measure_with`); with the system's own collection it was cold and measured every
      string again at each turn (about 45 ms of a search turn). The interface language's messages are built first by the warm-up, since
      any text the plugin thread asks for before it ends is built there. What the warm-up makes (the font files and family names, the
      typefaces) is a `Computed` (`crates/ui/src/computed.rs`), not a `OnceLock`: a thread that finds it unmade makes it itself and the
      first to finish publishes it, where a `OnceLock` made the second thread wait for the first for as long as `fc-list` took. Making it
      itself is a wait of its own when the value comes from a child process, so a root's first build must find everything made: the
      monospace family is part of the first stage, since the families of the first text any root measures include it (with it in the
      second stage and `fc-list` taking 1.5 s, the bar's first build was asleep for 1.5 s on the plugin thread; `slowed_programs` in
      `tests/desktop/bxdesktop/session.py` and `test_a_slow_fontconfig_does_not_hold_the_plugin_thread` hold `fc-list` that long).
      Only a host that never announces a warm-up (an application, a test) has roots that make the fonts themselves; `prepare_thread` does nothing
      until the warm-up has ended (Skia's font manager and the FreeType lock are held in it). With `BINGUX_SHELL_TIMING=1` the host logs `shell-warm-up ...` (info): the warm-up's wall and CPU time, how long roots waited (its first stage) and each part's time. It logs `shell: slow
callback` (warn) for any plugin callback that held the thread that long, split into CPU time, time runnable in the run queue
      (`runnable_wait_us`, the machine's load) and time asleep (`asleep_us`, a wait): only the last is a defect of the code.
    - Pictures that change are made on a worker. A metric graph is a new SVG at every reading, and rasterising one on the plugin thread
      was 11 ms: the metrics popup's sixteen were one turn of 183 ms of CPU. They are rasterised on a worker now, the last picture
      stays up until the next lands (`SvgViewer::keep_previous`), and each goes when nothing shows it. A day of the calendar renders
      when what it shows changes: a cell that compared the handler it was given (a new one at each render of the grid) rendered 126
      times, three passes of 42 cells, when the popup opened (62 ms of layout); it renders 42 times.
    - A card that has an icon shows whole: the OSD root draws `osd_idle` before its first record (the icons the desktop's senders ask for,
      rasterised ahead in the tints the card uses), and an entrance waits until `EmbedRoot::is_whole` says the tree is built and every
      picture in it has landed (`design/surfaces/osd.md`).
    - The wallpaper's whole-picture write (30 ms at 4K) is covered by the tiles and the pacing above, and has its own budget.
      **Reload and shutdown.** Gnoblin never unmaps a retired plugin library (`gnoblin-plugin-host`, `native.rs`, `retire.rs`:
      `RetirePolicy.allow_unload` is false and no plugin exports `gnoplugin_unload_safe`). A generation's nodes, listeners and timers go
      with it. The library stays mapped and Gnoblin refuses the 33rd retired library with a message to restart the session, so each
      reload costs about 40 MB of address space until then (`docs/desktop-shell.md` tells a plugin developer how to restart). Threads that a
      plugin starts are `bingux_shell_host::Worker`s: told to stop by `on_shutdown`, which runs on the plugin thread when the
      generation retires and before its registrations go. A drop sets the thread's stop flag and runs its wake-up (kill the child,
      close the channel) and never waits for the thread: a thread that is mid-decode or mid-write ends alone when that is done, which
      cannot run unmapped code because the library is never unmapped, and its `Poster` refuses work once the generation has retired.
      **The end of the session** is not a reload: the compositor runs every plugin's shutdown hooks on the plugin thread, then ends the
      process as soon as that thread returns (`InProcPlugin::stop` gives it two seconds and then abandons it), and a thread still
      writing dies with the process. A plugin counts the writes it has queued (`bingux_shell_host::Pending`: an atomic add on the plugin
      thread, no wait), and its hook waits for them, once and for `SHUTDOWN_WAIT` (600 ms) at most: the sidebar's store (a note typed
      just before logout is in its file) and the Do Not Disturb write of the notifications plugin (a `gsettings` child that a detached
      thread has not yet started). A hook that finds nothing queued returns at once; a reload runs the same hook, which then waits
      only as long as the write that is under way.

**Panics.** Gnoblin catches a Rust panic in a plugin callback, logs it and delivers the next event (plugins build with
`panic = "unwind"`; `abort` does not compile). The shell's turn is such a callback, so a panic in a render leaves the plugin
running (`tests/desktop/session/test_host_hello.py`). A turn that unwinds still clears the flag that records "a turn was asked
for", so a request queued after the panic asks the plugin thread for a new turn (`shell/host/tests/contract.rs`). Not contained: an abort or a fault in C and C++ code (Skia, FreeType,
fontconfig), a stack overflow, running out of memory, `process::exit`, and a callback that never returns (after 30 s Gnoblin lets go
of every plugin; a locked session stays locked). Each of those ends or hangs the compositor, not only the plugin.

**Skia, fonts and the libraries one process holds.** Each plugin library links its own bingux-ui, Freya and Skia (about 39 MB each).
`readelf --dyn-syms` shows each exports only `gnoplugin_entry_v1`; everything else is local, and plugins are opened `RTLD_LOCAL`,
so no symbol of one plugin binds to another. Statics, thread-locals, the font manager, glyph caches and Rust's panic hook are
per library. The only shared pieces are the system's fontconfig and FreeType shared libraries, which every plugin uses through its
own handles. A plugin therefore builds its own text engine (`prepare_thread`, on its second turn). Sharing one Skia would need
a common library the plugins link dynamically; that is not done, and the memory table in `docs/desktop-testing.md` says what it costs.

**What stays a program, and why.**

- `lock`: an `ext-session-lock` client; its PAM modules and authentication must not load into the compositor.
- `greeter`: a Wayland client of the session manager's compositor, not of the desktop's Gnoblin.
- `installer`: a Wayland client of the installer's own session.
- `bingux-searchd`: a daemon with its own index and socket that outlives the shell; a plugin only asks it.
- the preview worker: renders documents for the search preview with untrusted file parsers, so a fault ends the worker, not the compositor.
- `bingux-statusd`: the metrics and state feed other programs read over its sockets; it runs whether or not the shell does.
- `bingux-audio-meter`: a child program that listens to the sound server and prints streams. One plugin of the session starts it and tells the others the lists ("The audio meter" below); it kills it on retire.
- the `gsettings monitor` children: `gsettings` has no library API without GLib in the compositor; the notifications plugin starts one and kills it on retire.

## Notifications

The notifications plugin owns the history. A plugin that shows what is in it (the dock's badges and its menu cards, the
switcher's counts) reads it through one export and one event, never from `history.json`, and acts on a card of it through two
more exports. `bingux_shell_host::notifications::follow` is the reader's half: it listens first, asks second, and calls the reader
with the answer now and after each event.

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

The history centre is open (`notifications::history status` says `"open":true`) only once its popup is made and the compositor
has given it the keyboard (`Hooks::on_keyboard`), so a key sent after the status says open is heard; a request to open it is
served in the host's next turn.

## The audio meter

The dock's tiles and the switcher's cards both show which application plays sound, and both need the lists `bingux-audio-meter`
prints. The session runs one meter, whichever of the two plugins are loaded: one plugin owns it and the others read it through one
export and two events, as the notifications are shared (`bingux_shell_host::sound` holds it, so no plugin writes it again).

- **Export `bingux.audio.streams`** takes no arguments and answers the meter's last list, as the meter printed it: a JSON array of
  `{"id", "properties": {"application.id", "application.desktop", "application.process.binary", "application.name",
"node.name"}}`, `[]` before the first. The plugin that holds the export owns the meter.
- **Event `bingux.audio.changed`** takes no arguments. The owner emits it after each change of the list, the end of the meter
  included (the list is `[]` until it is started again, three seconds later). A reader calls the export again on each one.
- **Event `bingux.audio.released`** takes no arguments. The owner emits it when it lets go (its plugin was turned off or reloaded),
  after it killed the meter and gave up the export.

A plugin that starts (`Sound::start`) listens to both events, then asks for the export. An answer makes it a reader. No answer
makes it the owner: it starts the meter on a `Worker`, exports the list and emits `bingux.audio.changed` for every change. Plugins
start one after another on the one plugin thread, so the second always finds the first's export: there is no moment with two
meters, in either load order and with either plugin turned off. A reader that hears `bingux.audio.released` asks again and, with
nobody answering, becomes the owner.

Why this and not the alternatives:

- **One plugin always owns it** (say the switcher, with the dock reading it): the dock then does not work with the switcher turned
  off, which the dock must. Ownership that falls to whichever plugin is there needs the export and the release event above anyway.
- **A meter that several readers connect to** (a socket the meter serves): a program that outlives the shell and has to be
  started, found and cleaned up by something. The compositor's export table already finds the owner and ends it with its plugin.
- **Reading the owner's files**: a plugin never reads another's files; the export is the one channel.

Nothing polls. A reader sleeps until an event, and the meter's thread sleeps in the kernel on its pipe.

## binguxctl on the plugin session

`binguxctl` (`tools/binguxctl`, documented in `docs/binguxctl.md`) is the shell's public command. Its callers (Settings' Identify
action and the first-login reopen, the desktop portal's Screenshot request, the media keys, scripts) keep the command line and the
JSON they parse; what it talks to is Gnoblin. It reaches a plugin only through `gnoblinctl plugin call`, never through a
private channel, and finds the answers it needs in the exports of this page. An export that answers plain text (`ok`) is checked
and prints nothing, as the old command did; the ones that answer JSON print it.

| Command                                                         | Plugin session                                                                                     | Export it needs that is not there yet                                                     |
| --------------------------------------------------------------- | -------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------- |
| `status`                                                        | one call of each panel's status export below, `null` for a plugin that is not running              | none                                                                                      |
| `reload`                                                        | `gnoblinctl config reload`                                                                         | none                                                                                      |
| `list`                                                          | `gnoblinctl plugin list`: every export                                                             | none                                                                                      |
| `search open\|close\|toggle\|status`, `search query TEXT`       | `search::open`, `close`, `toggle`, `status`, `query` (`status` is new)                             | none                                                                                      |
| `calendar`, `metrics`, `keyboard` `open\|close\|toggle\|status` | `top-bar::panel NAME ACTION` (new)                                                                 | none                                                                                      |
| `notifications open\|close\|toggle\|status`                     | `notifications::history ACTION`                                                                    | none                                                                                      |
| `notifications list`, `clear`                                   | `notifications::list`, `notifications::clear` (new)                                                | none                                                                                      |
| `notifications dismiss ID`, `invoke ID ACTION`                  | `bingux.notifications.dismiss`, `bingux.notifications.invoke`                                      | none                                                                                      |
| `dnd on\|off\|toggle\|status`                                   | `notifications::dnd ACTION`                                                                        | none                                                                                      |
| `sidebar open\|close\|toggle\|select\|edge\|status`             | `sidebar::open`, `hide`, `toggle`, `select`, `edge`, `status`                                      | none (`popout` and `dock` say the plugin has none)                                        |
| `switcher status\|close`                                        | `switcher::status`, `switcher::close`                                                              | none                                                                                      |
| `identify show CONNECTOR...`, `identify hide`                   | `window-tools::identify JSON`, `window-tools::identify-hide`                                       | none                                                                                      |
| `ipc introduction show\|dismiss\|status`                        | `window-tools::intro show\|dismiss\|status`                                                        | none                                                                                      |
| `ipc TARGET METHOD ARG...`                                      | the export `TARGET::METHOD`                                                                        | none                                                                                      |
| `dock list\|pin\|unpin\|move\|launch\|activate`                 | `dock::list`, `pin`, `unpin`, `move`, `launch`, `activate` (new)                                   | none                                                                                      |
| `apps list [TEXT]`                                              | the desktop files of `XDG_DATA_DIRS`, as a menu lists them                                         | none                                                                                      |
| `apps launch ID [--new-window]`                                 | `dock::launch_app ID NEW_WINDOW` (new): the dock's launch feedback, for any installed app          | none                                                                                      |
| `windows list`                                                  | `dock::windows` (new), else `gnoblinctl window list`                                               | none                                                                                      |
| `windows activate\|minimize\|restore\|close ID`                 | `gnoblinctl window call ID focus\|set_minimized\|close`                                            | none                                                                                      |
| `audio status\|volume\|up\|down\|mute\|unmute\|toggle`          | `wpctl get-volume`, `set-volume`, `set-mute` on the default sink, or source with `--input`         | none                                                                                      |
| `audio devices`, `audio select ID`                              | `pw-dump` (sinks, sources, the default) and `wpctl set-default`                                    | none                                                                                      |
| `media list\|status\|play\|pause\|toggle\|next\|previous\|seek` | the session bus: `org.mpris.MediaPlayer2.*` players through `busctl`                               | none                                                                                      |
| `settings [ADDRESS]`                                            | starts `bingux-settings` detached (no IPC)                                                         | none                                                                                      |
| `controls open\|close\|toggle\|status`                          | `controls::panel ACTION`                                                                           | none                                                                                      |
| `controls page NAME [--input]`                                  | `controls::page NAME [--input]`                                                                    | none                                                                                      |
| `capture open\|show\|status\|options\|configure\|stop`          | `capture::open`, `show`, `status`, `options`, `configure`, `stop`                                  | on `sp/capture-emoji`, not on `feat`                                                      |
| `capture toggle`, `capture cancel`                              | the shortcut's rule from `capture::status`, then `capture::stop`, `close` or `open`                | on `sp/capture-emoji`, not on `feat`                                                      |
| `capture take`                                                  | none                                                                                               | `capture::take` (capture)                                                                 |
| `capture request\|result\|cancel-request ID`                    | `capture::request_interactive`, `request_desktop`, `request_result`, `request_cancel` (the portal) | the four `capture::request_*` (capture)                                                   |
| `emoji open\|close\|status`                                     | `emoji::open`, `close`, `status`                                                                   | on `sp/capture-emoji`, not on `feat`                                                      |
| `network`, `vpn`, `bluetooth`, `power`, `night-light`, `awake`  | none                                                                                               | `controls::network`, `vpn`, `bluetooth`, `power`, `night_light`, `awake` (control-centre) |
| `controls list\|show\|hide`                                     | none                                                                                               | `controls::visibility` (control-centre)                                                   |
| `keyboard list\|select\|next\|previous`                         | none (the bar reads the sources, but a plugin cannot select one)                                   | `top-bar::keyboard`, and Gnoblin input-source selection                                   |
| `privacy status`                                                | `top-bar::privacy` (new)                                                                           | none                                                                                      |
| `ipc shortcuts requestShortcuts\|requestResult\|cancelRequest`  | `window-tools::shortcuts request\|result\|cancel` (new): the approval dialog the portal asks for   | none                                                                                      |
| `ipc extensions ...`                                            | none: QML shell extensions are not ported                                                          | none                                                                                      |

The exports marked new are the plugins' own, each with a contract or scenario test in its crate and a session scenario in
`tests/desktop/session/test_binguxctl.py`:

- **`top-bar::panel NAME ACTION`** (`calendar`, `metrics` or `keyboard`; `open`, `close`, `toggle` or `status`) presses the bar's
  control as a pointer does and answers `{"open":BOOL}` for `status`, `{"ok":true,"open":BOOL}` for an action, and
  `{"ok":false,"error":TEXT}` when the panel could not come up (its control is not on the bar, or the keyboard has no sources).
- **`search::status`** answers `{"open":BOOL,"query":TEXT}`.
- **`notifications::list`** answers every card of the history, newest first, as `{"notifications":[{"id","app","summary","body",
"actions":[{"id","text"}]}]}`; `id` is the number `bingux.notifications.dismiss` and `invoke` take. **`notifications::clear`**
  dismisses them all and answers the history status.
- **`dock::list`** answers `{"apps":[{"id","name","index","pinned","windows"}]}`; **`dock::pin ID`**, **`dock::unpin ID`**,
  **`dock::move ID POSITION`**, **`dock::launch ID`** and **`dock::activate ID`** answer `{"ok":true}` or `{"ok":false,"error":TEXT}`;
  **`dock::launch_app DESKTOP_ID NEW_WINDOW`** starts any installed application with the dock's launch feedback and answers
  `{"ok":true,"pending":true,"id":ID}`; **`dock::windows`** answers `{"windows":[{"id","appId","title","active","minimized"}]}`
  with the compositor's window ids.
- **`top-bar::privacy`** answers `{"available","microphoneCaptures","cameraInUse","microphoneApps":[{"name","detail"}]}` from the
  bar's privacy indicator. Screen sharing and recording are not in the plugin's model yet, so the old `screenSharing*`,
  `recording` and `elapsed` keys are not answered.
- **`window-tools::shortcuts request ID JSON`**, **`result ID`** and **`cancel ID`** are the approval of global shortcuts that
  `services/portal` asks for. `request` opens a dialog (`Allow shortcuts for NAME`, or `Change shortcuts for NAME` for mode
  `configure`) that lists each shortcut as a row, its description over its keys with a switch (a row without keys has a
  switch that cannot be moved), and answers `{"ok":true}` or `{"ok":false,"error":...}` (one request at a time; an ID is
  used once). Allow approves the rows that are switched on (all that have keys, to start with) and is disabled while none
  is, Deny or Escape refuses, and a card that goes without an answer is a refusal. `result` answers
  `{"id","state":"pending|approved|denied|cancelled|unknown","approved":[{"id","accelerator"}]}`; a finished request is kept
  120 s. `cancel` ends the pending request.

`gnoblinctl plugin call` types a bare argument (a whole number, a decimal, `true` or `false`, else text) and reads no quotes, so
`binguxctl` sends what it was given and an export that takes text reads any scalar as the characters it was typed with
(`bingux_shell_host::args::text`): `search query 2024` searches for `2024`. A decimal keeps only what a float prints (`1.50` is
`1.5`), so an export that must keep such a text takes it inside a JSON document.
