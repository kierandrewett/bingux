# Surface: the dock

The dock is a bar of app tiles along the bottom of the primary output: the pinned apps, the running apps that are not pinned,
folders, and a menu for each. It is the Gnoblin plugin `shell/plugins/dock`; it replaces `Dock.qml`, `DockAppMenu.qml`,
`DockFolderMenu.qml`, `DockFolderPopup.qml`, `DockFolderIcon.qml`, `DockPointMenu.qml`, `DockWindowMenu.qml`,
`DockWindowActions.qml`, `DockWindowIndicators.qml`, `DockBadge.qml`, `DockTooltip.qml`, `DockActivity.qml`,
`DockNotifications.qml`, `AppIcon.qml`, `IconAccent.qml`, `LaunchFeedback.qml`, `ReorderSlide.qml` and `DockFolders.js` of
the Quickshell shell (file and line numbers below are from the last revision that had them, `shell/bingux/`). The tiles are
`bingux_ui::desktop::dock_strip`; the menus are `bingux_ui::desktop::desk_menu` (`design/surfaces/menu.md`).

## What it is, what opens it

- The dock is mapped once, when its first data is in (`startupReady`, `Dock.qml:271-322`: preferences, then 60 ms, or 1.5 s at
  most). It never hides and has no autohide. `desktop.dock = false` unmaps it (`shell.qml:1372`); the plugin then stays idle.
- It is on one output, the one the top bar is on (`shell.qml:1360-1362`): the primary output. Windows of every output are in it.
- Entry points:

| Source                                    | What it does                                             | Plugin                                         |
| ----------------------------------------- | -------------------------------------------------------- | ---------------------------------------------- |
| Pointer on a tile                         | section "Pointer"                                        | the dock's input                               |
| `pin` desktop command (`shell.qml:222-229`) | pins or unpins an app                                    | event `bingux.dock.pin` (id, pinned)           |
| `launch-start` / `launch-end`             | the pill under the app while another surface launches it | events `bingux.dock.launch-start` / `-end`     |
| `closeMenus()` (`shell.qml:262,288,313`)  | closes the dock's menus and card                         | event `bingux.panel.opened`                    |
| `applicationInteracted`                   | closes the search panel                                  | event `bingux.dock.interacted`                 |
| `binguxctl actions dock ...`              | list, pin, launch, activate, move                        | not ported: the command channel is the QML's   |

## Geometry (`Dock.qml:44-58, 1776-1780, 1966-1996`)

All numbers are logical pixels.

| Quantity               | Formula                                       | Icon 56 | Icon 32 | Icon 80 |
| ---------------------- | --------------------------------------------- | ------- | ------- | ------- |
| tile (`itemSize`)      | icon + 16                                     | 72      | 48      | 96      |
| surface height         | tile + 16                                     | 88      | 64      | 112     |
| window / reserved room | tile + 16 + 16                                | 104     | 80      | 128     |
| gap under the surface  | (window - surface) / 2                        | 8       | 8       | 8       |
| plate radius           | `insetRadius(24, 8)`                          | 16      | 16      | 16      |

- **Icon size** is `desktop.dock_size` (32..80, default 56), a ceiling: it shrinks, never below 32, so the whole row fits
  (`iconSizeForWidth`: `floor((width - 24 - fixed) / n - 16)`, `fixed = (n - 1) * 4 + (12 between sections) + 16`). Below 32 the
  row scrolls with the wheel.
- **Surface width** is `min(width - 24, row + 16)`, the row `n * tile + (n - 1) * 4 + 12 * sectionPresence`. With six tiles
  it is 468, with eight in two sections 632. `desktop.dock_alignment` puts it 12 from the left, the middle, or 12 from the right.
- **Radius 24**, fill `Theme.shellSurface`, a 1 px `outline` inside and a 1 px `panelOuterOutline` outside, blurred behind
  (flat, opaque and unblurred under software rendering). No shadow.
- **The nodes** (plugin): the surface is a node exactly as wide as its row, so the host's corner mask, strokes and blur
  fit it; it is moved and resized as the row grows (`Handle::set_surface`). Under it an invisible strip takes the input of the
  gap down to the output's edge (the QML's input region reached there: a click on the last pixel row hits a tile). A third
  surface draws nothing and reserves the window's height along the bottom edge.
- **Enter**: the surface slides up from `(window + tile + 16) / 2` below its place over 360 ms, out cubic, once.

## Tiles

- A slot is `tile * progress` wide; tiles are 4 apart; the last pinned tile has `12 * sectionPresence` more on its right, and a
  1 px, `tile / 2` high divider sits half a gap after it.
- **Plate**: pressed, else hover (pointer, or the tile's menu open), else the elevated card when the app has the focused
  window, else clear. Radius 16, no motion.
- **Icon** 56 square in the 72 tile, `presentation.icon` (`desktop.widget_options["app:<id>"]` can change label and icon;
  `containers.dock.display` can show text). A failed launch draws it at half strength (and, with a GPU, grey).
- **Badges** (24 px circles): notifications (top right, `#e52f3c`, bold count, "99+"), audio (bottom right, icon colour),
  launch failure (bottom left, `danger`), the pin preview while an unpinned tile is over the pinned section (top left). Fade
  in 120 ms; the audio badge fades out over 2 s.
- **Window dots** (`DockWindowIndicators.qml`): at most four 6 px dots, the focused one a 16 px accent pill; with more windows
  the strip scrolls (240 ms out quart) and marks the hidden side. While a launch waits it is a 16 x 6 pill with a bar that
  sweeps (750 ms); when the window comes the pill fills and the dots grow in (240 ms out back).
- **Folder tile**: a rounded tile in the folder's colour (28 % over the popup surface, 38 % while its card is open) with a
  1 px edge, a 2 x 2 grid of its apps' icons (3 x 3 from five apps on an icon of 44 or more; the last cell "+N"), the focused
  app's plate, and a badge at the corner for a focused app the grid does not show. It pulses 1, 0.68, 1 (170 ms legs) under a
  drag.
- **Coming and going**: a new tile grows from 0 to its slot over 360 ms (out cubic) and slides from its neighbour; a leaving
  tile shrinks in 360 ms (in-out cubic), fading in its first third, and its slot stays until it is gone (at most 760 ms).

## Pointer (`Dock.qml:2341-2462`)

- Hover: the plate, and the tooltip after 500 ms (at once while one is up or one went within a second; 120 ms to hide after
  leaving, cancelled by entering another tile; a press hides it; none while a menu is open or a tile is dragged).
- Left click, by `desktop.dock_click`: `toggle` (default), `focus`, `launch`. `toggle` of an app with no window launches it;
  of the app that has the focus minimises its other windows first and then it, and remembers it; otherwise it brings back the
  window minimised last, else the remembered or focus-history window.
- Middle click, by `dock_middle_click`: `launch` (a new window), `close` (every window), `none`.
- Right click: the app menu (32 ms after the press, once the card is ready); a folder: its menu.
- Wheel: scrolls a row that overflows; else cycles the windows of the app under it (a minimised one first; one turn per
  140 ms; `dock_scroll = none` ignores; `dock_scroll_direction = reverse` flips).
- **Drag**: 8 px starts it. The tile follows the pointer along the row (scale 1.06); the others make room at the slot nearest,
  after a 160 ms pause, over 180 ms. Out of the row by 18..52 px the tile fades (115 ms) and an icon (scale 1.08) follows the
  pointer on a card of its own. Released over the row it settles into its slot (180 ms) and the order is saved; over another
  app's middle (half an icon wide, 0.65 high) for 420 ms it opens that folder, and released on it makes a folder of the two
  (named "Folder", in the accent's colour, opened to rename); dropped on an open folder's card it joins it where the pointer is.
  An app with no desktop entry stays in its section; only an app with one is pinned by crossing the divider.
- The pointer is held by the host while the button is down (`Handle::grab_pointer`), so a drag goes on outside the surface.
- Keyboard: none reaches the dock in the QML (`keyboardFocus: None`), so the tiles' Tab, Enter and Ctrl-arrow handlers
  never ran; the port has none. Menus and the folder's card take the keyboard while open.

## Launching

`launch()` (`Dock.qml:1609-1656`): an attempt waits 20 s for a window the group did not have; a new window ends it, a deadline
fails it ("No new application window appeared. The app may still be starting or running in the background.") with a
notification "Could not open <app>" and a failure badge for five minutes (the tooltip adds " - Could not open; click to
retry"). The compositor is told through `g.launches().begin_with` (the QML called `org.gnoblin.LaunchFeedback.Begin` over
D-Bus) and the program is `launch-application.py --dock-feedback [--new-window] -- <id>` (`BINGUX_APP_LAUNCHER_HELPER`,
`BINGUX_PYTHON`, `BINGUX_HELPER_DIR`). The tile's icon grows to four times and fades over 260 ms from its bottom centre on a
card of its own. A window with no app id that appears while a launch waits joins that launch's group.

## Data

| What                | Source                                                                                                          |
| ------------------- | --------------------------------------------------------------------------------------------------------------- |
| Windows             | the compositor's tree (`host.windows()`, `on_client_created`, `on_window_property_changed`); `toplevel_id` is read with them |
| Window actions      | `Client::focus`, `raise`, `set_minimised`, `close`, after showing the window's workspace                          |
| Applications        | `bingux_ui::platform::apps::scan`, again when an `applications` directory changes                                 |
| Preferences, layout | `bingux.toml` `[desktop]` (`dock_size`, `dock_alignment`, `dock_click`, ..., `dock_apps`, `dock_folders`), read twice a second; while `dock_apps` is not saved, the pins and the order are in `gnoblin/dock.ini` of the configuration directory, in the QML's own format (`pinnedApps` and `unpinnedApps` are the additions and removals, `order`, `observedOrder`), and only `dock_folders` goes to `bingux.toml` |
| Notifications       | the history file of the notifications plugin, read again when it changes (`feeds.rs`)                             |
| Audio               | the output of `bingux-audio-meter`, started again three seconds after it exits (`feeds.rs`)                       |

Ordering (`refreshAppGroupsNow`): pinned groups first by the saved order, then running ones by when their newest window
opened; folder members are hidden in their folder; a group that went keeps its slot until its exit is over.

## Differences from the QML shell

Each is a decision or a gap; none is hidden.

- Window rectangle for the minimise animation (`setRectangle`): Gnoblin has no taskbar rectangle, so a window minimises to
  its own place (needs a Gnoblin addition).
- Sticky windows and the window capability flags (`minimizable`, `maximizable`, `closable`) for the window menu: not in
  Gnoblin yet (gap G7); the menu offers every action.
- Dock widgets (`layout.dock`) and the desktop editor's raise and drop area: the editor is not a plugin yet.
- The tooltip's warm state (a tooltip up or just gone) is the dock's own; the QML shared it with the bar's tooltips.
- Steam games (`steam-games.py`, `SteamApplications.js`): not ported.
- Audio badges need `bingux-audio-meter` (or `BINGUX_AUDIO_METER`) and notification badges the history file the notifications
  plugin writes (`$XDG_STATE_HOME/bingux/notifications/history.json`); a session without them shows no such badge.
- The activation token a click passes to the launcher (`LaunchActivation`) is not requested.
- The icon's drop shadow, the cut-out round a badge and the greyscale of a failed launch's icon are GPU effects of the QML
  that bingux-ui has no equivalent of yet.
- The app menu has no media controls (`Mpris` players) and no notification cards: a menu of an app with notifications is the
  wider 320 px one, but it shows only its rows. Both need a media-player service and the card component of the notification
  history.
- The window-actions menu offers Restore or Minimise, Maximise, Fullscreen and Close. "Move to <workspace>" is not offered: the
  plugin does not list workspaces yet. The "..." button of a window row opens it at the button's place as the layout
  arithmetic gives it, within a few pixels of the QML's (the menu component does not report where a row's button is).
- A window row's "..." and "x" buttons and the menu's keyboard ring are the component's; the arrows walk the rows, and Escape
  closes.
