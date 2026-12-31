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
  most). It has no autohide. `desktop.dock = false` unmaps it (`shell.qml:1372`) and turning it on maps it again, with no restart: the
  plugin hides its three surfaces, reserves no room while it is off, and keeps running (the edge below says it is hidden).
- It is on one output, the one the top bar is on (`shell.qml:1360-1362`): the primary output. Windows of every output are in it.
- Entry points:

| Source                                      | What it does                                             | Plugin                                       |
| ------------------------------------------- | -------------------------------------------------------- | -------------------------------------------- |
| Pointer on a tile                           | section "Pointer"                                        | the dock's input                             |
| `pin` desktop command (`shell.qml:222-229`) | pins or unpins an app                                    | event `bingux.dock.pin` (id, pinned)         |
| `launch-start` / `launch-end`               | the pill under the app while another surface launches it | events `bingux.dock.launch-start` / `-end`   |
| `closeMenus()` (`shell.qml:262,288,313`)    | closes the dock's menus and card                         | event `bingux.panel.opened`                  |
| `applicationInteracted`                     | closes the search panel                                  | event `bingux.dock.interacted`               |
| `binguxctl actions dock ...`                | list, pin, launch, activate, move                        | not ported: the command channel is the QML's |

## Geometry (`Dock.qml:44-58, 1776-1780, 1966-1996`)

All numbers are logical pixels.

| Quantity               | Formula                | Icon 56 | Icon 32 | Icon 80 |
| ---------------------- | ---------------------- | ------- | ------- | ------- |
| tile (`itemSize`)      | icon + 16              | 72      | 48      | 96      |
| surface height         | tile + 16              | 88      | 64      | 112     |
| window / reserved room | tile + 16 + 16         | 104     | 80      | 128     |
| gap under the surface  | (window - surface) / 2 | 8       | 8       | 8       |
| plate radius           | `insetRadius(24, 8)`   | 16      | 16      | 16      |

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
- **The top edge** (`Dock.qml:446`, `dockTopFromBottom = height - dockSurface.y + margins.bottom`): the distance from the output's bottom
  to the top of the surface, `surface height + gap under it` (`icon + 40`: 96 for icon 56, 120 for 80, 72 for 32). The dock exports it
  as `bingux.dock.edge` (no arguments; JSON `{"version":1,"output":CONNECTOR,"top":PX,"visible":BOOL}`) and emits
  `bingux.dock.edge-changed` whenever the answer changes and when the plugin goes (`bingux_shell_host::dock_edge`; the same pair of
  an export and an event as `bingux.notifications.apps`, each reader listens first and asks second). `visible` is the QML's
  `dock.visible`: the first data is in and `desktop.dock` is on. The value is in logical pixels, so the output's scale does not change
  it, and it applies to every output, as the QML's one number did. It is the settled edge: the QML's value moved with the 360 ms slide-in
  (`verticalCenterOffset`), which no card placed in the first moments of a session can show. A session with no dock report (the plugin
  is not loaded, has not answered yet, or has gone) lays out as the QML with `desktop.dock` off, the only no-dock state the QML had
  (`Edge::absent`: 96, not visible). There `Dock` is not visible (`shell.qml:1324`: `visible: dock.startupReady &&
profileSettings.dockEnabled`), and `dockTopFromBottom` (`Dock.qml:446`) keeps the value of a settled dock of the default size
  (a 104 px window with the 88 px surface centred in it: 96 over the bottom), so each reader's own formula gives the QML's number:
  104 for the cards (`shell.qml:334`), `max(104, 96)` = 104 for the popups (`shell.qml:541,574`), and 0 for search
  (`shell.qml:209`, `dock.visible ? .. : 0`). Before the QML dock had started, `dockTopFromBottom` was near 0 while the surface slid in
  (`enterOffset`, `Dock.qml:274`): a slide-in and not a layout, which the plugin's settled edge does not follow. What each reader keeps
  clear of:

    | Reader                                             | Room it keeps under it                          | QML                                            |
    | -------------------------------------------------- | ----------------------------------------------- | ---------------------------------------------- |
    | OSD card (16 over it)                              | `top + 8` (`dockTopFromBottom + dockPadding`)   | `OsdSurface.qml:60` (removed with the QML OSD) |
    | Control centre, notification centre (history list) | `max(104, top)`                                 | `shell.qml:541,574`                            |
    | Search (an open card follows it)                   | `max(104, top)` while the dock is shown, else 0 | `shell.qml:209`                                |

    The workspace label stands over it as the OSD does (`shell.qml:334`). The sidebar does not read it: the QML's sidebar kept a constant
    `Theme.dockExclusiveHeight` while `desktop.dock` is on (`TerminalSidebar.qml:241`, `SidebarPanelWidget.qml:38`), and so does the
    plugin (`DOCK_CLEARANCE`, `bingux_shell_host::dock_edge::EXCLUSIVE_HEIGHT`). The plugins' `dock-clearance` settings are gone.

## Tiles

- A slot is `tile * progress` wide; tiles are 4 apart; the last pinned tile has `12 * sectionPresence` more on its right, and a
  1 px, `tile / 2` high divider sits half a gap after it.
- **Plate**: pressed, else hover (pointer, or the tile's menu open), else the elevated card when the app has the focused
  window, else clear. Radius 16, no motion.
- **Icon** 56 square in the 72 tile, `presentation.icon` (`desktop.widget_options["app:<id>"]` can change label and icon;
  `containers.dock.display` can show text). A failed launch draws it at half strength (and, with a GPU, grey).
- **Badges** (24 px circles): notifications (top right, `#e52f3c`, bold count, "99+"), audio (bottom right, icon colour),
  launch failure (bottom left, `danger`), the pin preview while an unpinned tile is over the pinned section (top left). Fade
  in 120 ms; the audio badge fades out over 2 s. Each is a sibling after the icon, so it is above it (`AppIcon.qml`: the
  notification badge's top is 4 px over the icon's top and its right edge 4 px past the icon's right edge, `anchors.margins: -4`):
  Freya paints by depth first, and the icon's tile is nested deeper than a badge's circle, so the badge takes a layer of its own
  (`BADGE_LAYER` in `crates/ui/src/desktop/dock.rs`, pinned by `the_notification_badge_is_a_24_px_circle_...`).
- **Window dots** (`DockWindowIndicators.qml`): at most four 6 px dots, the focused one a 16 px accent pill; with more windows
  the strip scrolls (240 ms out quart) and marks the hidden side. While a launch waits it is a 16 x 6 pill with a bar that
  sweeps (750 ms); when the window comes the pill fills and the dots grow in (240 ms out back). A minimised window keeps its
  dot, and the dot is the narrow muted one: see "A minimised window".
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
- Right click: the app menu opens with the click (the QML waited 32 ms, `menuPrepare`, for the card to lay out while hidden; the native card has nothing to prepare); a folder: its menu.
- Wheel: scrolls a row that overflows; else cycles the windows of the app under it (a minimised one first; one turn per
  140 ms; `dock_scroll = none` ignores; `dock_scroll_direction = reverse` flips).
- **Drag**: 8 px starts it. The tile follows the pointer along the row (scale 1.06); the others make room at the slot nearest,
  after a 160 ms pause, over 180 ms. Out of the row by 18..52 px the tile fades (115 ms) and an icon (scale 1.08) follows the
  pointer on a card of its own. Released over the row it settles into its slot (180 ms) and the order is saved; over another
  app's middle (half an icon wide, 0.65 high) for 420 ms it opens that folder, and released on it makes a folder of the two
  (named "Folder", in the accent's colour, opened to rename); dropped on an open folder's card it joins it where the pointer is.
  An app with no desktop entry stays in its section; only an app with one is pinned by crossing the divider.
- The pointer is held by the host while a drag lasts (`Handle::grab_pointer` for the dock's surface, `Handle::grab_popup_pointer` for
  an app carried out of a folder's card), so a drag goes on outside the node that took the press. One grab at a time on the seat.
- Keyboard: none reaches the dock in the QML (`keyboardFocus: None`), so the tiles' Tab, Enter and Ctrl-arrow handlers
  never ran; the port has none. Menus and the folder's card take the keyboard while open.

## The folder's card (`DockFolderPopup.qml`)

A left click on a folder tile (or hovering it with a dragged app for 420 ms, or making a folder, which opens it to rename) opens its
card: a popup of its own, centred over the tile and 8 px over the dock, 8 px inside the output's sides and 40 px under its top.
The QML's `ShellPopup` also clamps a card to `popupDockSafeBottom - height`, which the folder's card keeps at its default (the app
menu sets its own): `height - Theme.dockExclusiveHeight - 8`, where the exclusive height is the 88 px dock with its padding (104)
whatever the dock's size is. For a dock of the default size that puts the card's foot 16 px over the dock's surface, not 8 (the
reference capture measures the card's outline 17 px over the surface's), and a smaller dock leaves the card as high as that.
`FolderCardView` draws it from numbers the plugin's `FolderCard` works out; `FolderChrome` is its material (radius 28, the popup's
fill, a white outline at 11 % inside the edge, a black stroke outside it, the blur).

- **Size**: 3 columns of cells `icon + 30` by `icon + 34` (the dock's icon size held between 44 and 64), 18 px in from the sides and
  72 px under the top; one page has as many rows as it needs (`ceil(n / 3)`), several pages always three; the card is
  `72 + rows * cell + 8` plus 16 (one page) or 36 (the dots) plus the options' 92 when they are open.
- **Opening**: the apps fly from the mini icons of the tile (a fifth of the icon, at its middle, for an app the tile does not show)
  to their cells over 260 ms, out cubic, the labels and dots coming in over the last 30 %; the card fades in over 120 ms and out
  over 170 ms. Under reduced motion (software rendering) everything is at once.
- **Pointer**: a click on an app opens or focuses it as a click on its tile would, and closes the card. 8 px of drag with the button
  down carries it (it is drawn at 30 % in its cell and an icon of 1.08 follows the pointer, at 0.8 once it is outside the card; the icon is a free card of its own over the whole output, `DockFolderPopup.qml:281-293`, so it is not cut at the card's edge): over the card it settles into the cell
  under the pointer, a side of the card (34 px) turns the page every 550 ms, and outside it ("Release to take out of the folder"
  replaces the count) the apps' drop lands where `finishMemberDrag` says (on another folder's tile it joins that folder, on the
  dock's row it takes that place, anywhere else it goes just after its folder). A press on the grid that is not on an app and a
  move of 35 px across it turns the page, as does the wheel. The name is a label that becomes a text field when clicked (Enter or a
  press elsewhere keeps the text, Escape does not); the 36 px button at the top right opens the colours (nine swatches) and the
  Ungroup button, over 190 ms.
- **Keys** (the card takes the keyboard): the arrows, Home and End move over the apps (the first arrow only shows the ring), Enter
  or Space opens one, Ctrl and an arrow move it, Delete or Backspace takes it out of the folder, F2 renames, Page Up and Page Down
  turn the page, Escape closes.
- **A drag of the dock over the card**: the cell under the pointer lights as the drop (`dockDrop`), a side turns the page, and a
  release adds the app there. The dragged icon is the dock's own drag card (`dragLift`), which the card does not hide.
- **Closing**: an outside click, Escape, an app chosen, or the folder going (emptied by taking its apps out, ungrouped).

## Launching

`launch()` (`Dock.qml:1609-1656`): an attempt waits 20 s for a window the group did not have; a new window ends it, a deadline
fails it ("No new application window appeared. The app may still be starting or running in the background.") with a
notification "Could not open <app>" and a failure badge for five minutes (the tooltip adds " - Could not open; click to
retry"). The compositor is told through `g.launches().begin_with` (the QML called `org.gnoblin.LaunchFeedback.Begin` over
D-Bus) and the program is `launch-application.py --dock-feedback [--new-window] -- <id>` (`BINGUX_APP_LAUNCHER_HELPER`,
`BINGUX_PYTHON`, `BINGUX_HELPER_DIR`). The tile's icon grows to four times and fades over 260 ms from its bottom centre on a
card of its own. A window with no app id that appears while a launch waits joins that launch's group.

An application that is D-Bus activatable (`DBusActivatable=true` and a file name that is a bus name, as a file manager's is) is
started by the session bus, and GIO sends it `Activate` or `ActivateAction` without waiting for the reply. The helper first asks the bus
to start the name (`StartServiceByName`, 15 s) and goes on once the application owns it; GIO's call then goes straight to the
application, and the helper returns once that call is written to the bus. A call sent while the name has no owner waits in the bus, and
the bus drops it when its sender has gone: the application started, was told nothing and ended. An application the bus cannot start is
a launch failure, not silence. The wait is in the helper's `launch_local`, which the launch through the user manager
(`systemd-run --user`) runs in its unit too.

## Data

| What                | Source                                                                                                                                                                                                                                                                                                                                                                                                                     |
| ------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Windows             | the compositor's tree (`host.windows()`, `on_client_created`, `on_window_property_changed`); `toplevel_id` is read with them                                                                                                                                                                                                                                                                                               |
| Window actions      | `Client::focus`, `raise`, `set_minimised`, `close`, after showing the window's workspace                                                                                                                                                                                                                                                                                                                                   |
| Applications        | `bingux_ui::platform::apps::scan`, again when an `applications` directory changes                                                                                                                                                                                                                                                                                                                                          |
| Preferences, layout | `bingux.toml` `[desktop]` (`dock_size`, `dock_alignment`, `dock_click`, ..., `dock_apps`, `dock_folders`), read twice a second; while `dock_apps` is not saved, the pins and the order are in `gnoblin/dock.ini` of the configuration directory, in the QML's own format (`pinnedApps` and `unpinnedApps` are the additions and removals, `order`, `observedOrder`), and only `dock_folders` goes to `bingux.toml`         |
| Notifications       | the notifications plugin's export `bingux.notifications.apps`, asked again on each `bingux.notifications.changed` (`feeds.rs`, `design/shell.md`, "Notifications")                                                                                                                                                                                                                                                         |
| Media players       | Gnoblin's `Media` service (MPRIS), read when an app menu opens and then from the service's change events (a player coming or going, its track, playback, position and abilities: `Live::watch_media`); only the playhead of a playing card is moved by the plugin's own clock, every frame (every second under reduced motion) while its seek bar is not held, as `MediaControls.qml:139-146` does (`live.rs`, `media.rs`) |
| Audio               | the lists of `bingux-audio-meter`: from the plugin that owns the meter, else from a meter this plugin starts and owns (`bingux_shell_host::sound`; "The audio meter" below)                                                                                                                                                                                                                                                |

Ordering (`refreshAppGroupsNow`): pinned groups first by the saved order, then running ones by when their newest window
opened; folder members are hidden in their folder; a group that went keeps its slot until its exit is over.

## Native plugin and what stays a program

The dock is a native plugin: `libbingux_shell_dock.so`, loaded into the compositor (`design/shell.md`, "Native plugins"). Its
threads are `bingux_shell_host::Worker`s that the retire of its generation tells to stop: the preferences watch and the
applications watch, and the audio meter's reader when this plugin owns the meter.

The dock follows the desktop's colour scheme and accent while it runs (`bingux_shell_host::follow`) and keeps no appearance of its
own to draw with. Every root takes the appearance the host gives it, and every look of a node is a function of the appearance:
the dock's own look is `dock_look` and the folder card's is `folderhost::look`, both kept on the node by the content
(`EmbedContent::follow_look`), and the app menu's card is the shell's menu look (`bingux_shell_host::embed::menu_look`, the one
`ShellPopup.qml` gives every menu). The tooltip, the dragged icon and the launch icon draw their own fill in the tree and have no
node look to follow. `test_the_dock_and_its_menu_follow_the_desktops_accent_and_scheme_with_no_restart` changes the settings under
a running dock with its menu open.

Two things are programs, each started as a child:

- **The application launcher** (`launch-application.py`, `BINGUX_APP_LAUNCHER_HELPER`): it starts the application detached with
  `setsid`, so an application that crashes, or that outlives a reload of the dock, never reaches the compositor.
- **`bingux-audio-meter`**: it listens to the sound server and prints the playing streams (`design/shell.md`, "What stays a
  program"). Its output is read on a `Worker` thread, not in a poll on the plugin thread, and one meter serves the session.

### The audio meter

Decision: the meter stays a child program, its blocking read is a host `Worker`, and the session runs one meter for the dock and
the switcher. Whichever of the two plugins starts first owns it and tells the other the lists through the export
`bingux.audio.streams` and the events `bingux.audio.changed` and `bingux.audio.released`; either plugin works with the other turned
off, because a plugin that finds no owner becomes it (`design/shell.md`, "The audio meter", has the contract and the alternatives
that were turned down; the code is `bingux_shell_host::sound`, shared with the switcher). The reasons for the rest:

The meter is idle when nothing plays. Its loop wakes for what has a deadline (a stream in its attack or release, a monitor that may
have gone stale, a retry, the five second sweep) and sleeps in `poll` otherwise, instead of a tick every 50 ms; a monitor stream
delivers five peaks a second (it was twenty), and the freshness window is two periods and a margin, so a sound is still taken when it
has lasted 250 ms. A sink input that is on but silent leaves its monitor without a sample; the monitor is made again after 2 s, then
4 s, then 8 s while that goes on, and at once when the input changes. The list is printed once for each change.

- The read blocks until the meter prints, which can be minutes. The plugin thread is shared by every native plugin and a turn
  over 5 ms is a test failure, so the read cannot be there; a `Worker` is the form the host gives a blocking read.
- The sound server's client library would load into the compositor if the plugin listened itself: a fault in it ends the
  session. The meter as a child makes that a dead child, which the worker starts again three seconds later.
- Dropping the owner's `Sound` kills the child (the worker's wake-up), joins the thread, gives up the export and tells the
  readers, so a reload leaves no meter behind and a reader takes it over (`sound.rs`).

## A minimised window

What the QML does with one (`DockWindowIndicators.qml`, `Dock.qml`): nothing of its own. A tile has one dot per window, minimised or
not (`windows: dockButton.currentGroup.windows`, `Dock.qml:2334`; `onMinimizedChanged` only refreshes the groups, `:403-406`). A dot is
the 16 px accent pill when its window is `activated`, a 6 px muted dot otherwise (width and colour animate over 220 ms out cubic and
180 ms in-out sine; the strip is `windowCount * 8` wide, plus 10 when a window is in front). So for an app whose windows are all
minimised the QML shows narrow muted dots, but only because the compositor takes the keyboard from a window it minimises; the dock never
reads `minimized` for a dot, and the tile's plate (`Dock.qml:2141-2147`) and `folderAppState` (`:132-137`) use `activated` alone.

What the plugin did: the same, from the window's `focused` flag. The dock minimised a window by writing its `minimised` flag
(`Client::set_minimised`), which hides the window and leaves the keyboard with it, so a minimised window went on being `focused` and its
dot stayed the accent pill, the plate stayed lit, and nothing animated. A button on the title bar and the minimise key go through
Gnoblin's window state (`window_state.minimise`), which hands the keyboard to the topmost window still showing, or to nobody, so a
minimise from there changed the dot and the dock's own did not: two ways to ask for one change, and only one of them complete.

What it does now, and why:

- **One way to ask.** The dock minimises, restores, maximises and makes a window fullscreen through the window state (`Live::state`),
  the call every other caller makes (a title bar button, a key, the window menu). The keyboard moves on when the window that had it is
  minimised, a maximise keeps its restore rectangle and plays its motion. No dot or plate comes from what the dock last asked.
- **One place to read.** The dock never remembers what it asked. A window is **in front** when the compositor says it has the keyboard
  and is not minimised (`Window::in_front`, read from the tree's `focused` and `minimised`, and again on each change of either). The
  dot's pill, the tile's plate and a folder's app state use that, not `focused` alone, so a window that is hidden is never shown as the
  one in front, however a change of it arrived and whatever the keyboard still says for a turn.
- The dots are the same in every other respect: a minimised window keeps its dot, in its place in the strip, narrow and muted (6 px, the
  muted colour), and the strip is 18 px wide for one window with none in front (28 px with one in front). An app whose windows are
  all minimised has narrow muted dots, an app with some minimised has the pill on the one in front, and a window brought back and
  focused takes the pill again; each change animates as the dots always do (220 ms out cubic for the width, 180 ms in-out sine for the
  colour; none under reduced motion).

Tests: `scenarios.rs` (`a_minimised_window_is_never_the_one_in_front_even_while_it_still_has_the_keyboard`, and the one that has the
keyboard move on); `test_window_state.py` clicks the real tile and the real title bar button of the same window and reads the dot's
columns and colour from the pixels each time; `test_dock.py::test_the_dot_of_a_minimised_window_is_a_narrow_muted_one_and_the_restored_window_has_the_accent_pill_again`
does the tile alone, on both renderers.

## Differences from the QML shell

Each is a decision or a gap; none is hidden.

- Window rectangle for the minimise animation (`setRectangle`): Gnoblin #938 adds `window.minimise_target` and the minimise and
  restore motion, and the dock's side is Bingux #75. At the pinned revision a window's schema (`window.toml`) has `minimised`
  and no rectangle, `Client::set_minimised` and the policy's `minimise` take none, and the foreign-toplevel protocol's
  `set_rectangle` is validated and dropped (`zwlr-foreign-toplevel-management-v1`, "Nothing arranges minimised windows from it
  in this slice"). A window minimises to its own place until Gnoblin keeps a minimise target per window.
- Sticky windows (Gnoblin issue #962) and the window capability flags (`minimizable`, `maximizable`, `closable`) for the window
  menu: the tree has no sticky member, and the flags are accepted as absent, since `size_hints` and `kind` cover what it can say
  (`window-tools.md`); the menu offers every action.
- Dock widgets (`layout.dock`) and the desktop editor's raise and drop area: the editor is not a plugin yet.
- The tooltip's warm state (a tooltip up or just gone) is the dock's own; the QML shared it with the bar's tooltips.
- Steam games (`steam-games.py`, `SteamApplications.js`, `Dock.qml:457-481,1152-1195`): the installed games are read by `steam.rs`, a
  Rust port of the program, on a `Worker` (`dock-steam`) at start-up, every five minutes and when the applications change, and handed to
  the dock when they differ. The list is every `appmanifest_<id>.acf` of the Steam roots and the libraries `libraryfolders.vdf` names
  (`STEAM_DIR`, `~/.local/share/Steam`, `~/.steam/*`, the Flatpak's), with the cached icon (the theme's `steam_icon_<id>`, else a
  square image of Steam's library cache, else the capsule, header, logo or hero). A game is not a tile of its own: it names a window,
  as in the QML (`Apps::for_window`). A window whose app id is `steam_app_<id>`, or has none of its own and has the game's title (case
  and spacing aside, when one game has it), belongs to the game: with a desktop shortcut for it (an id `steam_app_<id>` or an `Exec`
  with `steam://rungameid/<id>`) the tile has the shortcut's name and the game's cached icon; with none it is an entry `steam_app_<id>`
  with the game's name and icon, which a click starts through the launcher (`launch-application.py` knows `steam_app_<id>`:
  `steam steam://rungameid/<id>`). A game's tile has the Steam mark (`AppBody` `Badges::steam`: the `steam` icon in a 24 px circle in
  the dock's surface colour, top left of the icon, `AppIcon.qml:143-152`).
- Audio badges need `bingux-audio-meter` (or `BINGUX_AUDIO_METER`) and notification badges the notifications plugin; a session
  without them shows no such badge.
- The activation token a click passes to the launcher (`LaunchActivation`, `Dock.qml:1583`, `--activation-token=`) is not requested
  (Gnoblin issue #963):
  the dock's surfaces are compositor buffer nodes, with no Wayland connection and no input serial of their own, and Gnoblin's SDK has
  no call by which a plugin asks for a token its windows trust (`launches` tokens are the caller's own keys, `spawn` mints none, and
  `gnoblin-services-impl/DESIGN.md`, "Activation tokens", says a plugin cannot mint an `xdg_activation_v1` token the compositor accepts).
  What is missing is a plugin-host call that returns a token naming the input event a node was pressed with
  (`Host::activation_token(app_id)`, refused without recent input), or a `spawn` option that sets `XDG_ACTIVATION_TOKEN` and
  `DESKTOP_STARTUP_ID` itself. The helper still takes `--activation-token` and hands it to a program through `XDG_ACTIVATION_TOKEN`, to a
  D-Bus activatable application in the `activation-token` and `desktop-startup-id` platform data of `Activate` and `ActivateAction`
  (when its entry says `StartupNotify=true`), so a token source in Gnoblin is all that is missing. The launcher starts with no token,
  as the QML does for an IPC launch.
- The icon's effects are bingux-ui's: `AppIcon::silhouette_shadow`, `cut_outs` and `desaturate` (freya-core's `EffectData`: `silhouette_shadow`,
  `cut_outs`, `desaturate`, drawn as a layer round what is inside an element, so they hold for an SVG icon and a raster one alike).
  The dock sets them as `AppIcon.qml:30-95` and `Dock.qml:2284-2289` do, and only with a renderer that draws the glass palette
  (`layer.enabled: !Theme.softwareRendering`): a shadow of the icon's shape (`desktop::ICON_SHADOW`, derived below), a clear ring 2 px
  wide round each badge (the badge's circle and `cutoutMargin`, scaled by the badge's opacity, so a badge fading in clears its ring
  as it comes) and the icon grey (Rec. 601 weights) while its launch has failed, with the half strength the failure also has.
- The shadow's blur is not a Gaussian: `AppIcon.qml:36-39` is a `MultiEffect` with `shadowBlur: 0.28` and `blurMax` left at its default of 32
  (`qquickmultieffect_p_p.h:160`, `blurMultiplier` 0 at `:161`; Qt 6.9.3, `qtdeclarative/src/effects`). The effect draws a pyramid, not a
  kernel:
    - `blurMax` 32 is blur level 2 (`qquickmultieffect.cpp:1687-1705`: above 16 and up to 32), which makes 4 blur items (`:1721`), each a 4-tap
      filter (`bluritems.frag:21-22`) at offsets of 1 texel of its own output in one axis and 0.33 in the other (`bluritems.vert:17-21`,
      `offset = (1 + blurMultiplier) / itemSize`, `:1640`), the first at half the padded source rounded up to a multiple of 8
      (`:1625`) and each next at half of that. The source is padded by `blurMax` on every side (`:1770`).
    - The shadow's alpha is a weighted sum of the source and the first three items (`multieffect.frag:89-96`), the weights from
      `lod = sqrt(shadowBlur * blurMax / 64) * 1.2 - 0.2` (`:1574-1577`, 0.249 here) by the hat functions of `getBlurWeights`
      (`:1579-1605`): 0.3197 the unblurred source, 0.4089, 0.2268 and 0.0446 the three items, and none of the fourth.
    - Measured by running that pipeline (bilinear taps, texture sizes as above, an opaque icon of 32 to 80 px at scale 1 and 2): the items'
      own spreads are about 1.6, 3.9 and 7.8 px, and the sum is 32 % a hard edge plus 68 % of something close to a Gaussian. Fitted by
      least squares over every size and both scales, with the 0.3197 share fixed, that Gaussian is sigma 2.45 to 2.65 px (mean 2.56) and the
      whole shadow is within 0.02 of Qt's alpha at scale 1 (0.11 at scale 2, where Qt's own textures are finer). One Gaussian does not fit
      (best sigma 1.7, off by 0.10; the earlier 4.48 px, taking Qt's 32 px radius as two sigma, off by 0.20).
    - So `ICON_SHADOW` is `SilhouetteShadow { y: 1.2, sharp: 0.3197, sigma: 2.56, colour: black at 34 % }`: the unblurred shape at 32 % of
      the shadow's strength and a Gaussian of 2.56 px for the other 68 %. Qt's offsets are fractions of the item, so the blur is the same
      number of logical pixels at every scale. The two parts are drawn as shadows of their own and composed over each other, not added: the difference is the product of their alphas, under 0.03 of the shadow's strength.
- A player card's play button and seek bar, and the audio badge and pin preview of a tile, are in the colour of the application's
  icon (`IconAccent.qml`, `bingux_ui::desktop::icon_accent`: the icon drawn at 32 px, its eight fullest colour buckets, the most
  saturated mid-light one, lifted to 3:1 on the card). The menu follows its rows when a player or a
  notification comes or goes while it is open, over 240 ms along out cubic in width and height as `popupHeight` and `popupWidth` do
  (`DeskMotion::MenuResize`), the host placing the card again at each step so it keeps the edge it hangs from; the card does not
  rebuild.
- The app menu's notification cards are the notification card in its menu form (`NotificationCard::in_menu`): the header with the
  time and, under the pointer, the close button, the summary, body, picture and action buttons, for the app's newest five (the
  export's `latest`). The close button and the buttons call `bingux.notifications.dismiss` and `bingux.notifications.invoke`; a
  click on a card with something to do invokes `default` and closes the menu. The cards are one list (`notification_list`) 8 px apart in
  a viewport of at most 320 px that scrolls, as `DockNotifications.qml:35` does; the menu does not grow with them. A small picture
  stretches a short card to the header, the gap and the picture (`NotificationStack.qml:539`). While there is more under the fold, and the palette is not the flat one of software
  rendering, the list's bottom 64 px fade (`NotificationStack.qml:346-380`: a mask whose alpha runs from 1 to `1 - bottomFade`
  through `smoothstep`; `layer.enabled` is off under the QML's software rendering). The engine has no mask layer, so the fade is
  the menu's surface (`DeskPaint::Popup`) painted over the foot with the alpha the mask takes away; where the QML lets the glass
  show through the cards, the surface lies over them instead.
- The window-actions menu offers Restore or Minimise, Maximise, Fullscreen, "Move to <workspace>" for every other workspace (when
  there is more than one) and Close. The "..." button of a window row opens it at the button's place as the layout
  arithmetic gives it, within a few pixels of the QML's (the menu component does not report where a row's button is).
- A window row's "..." and "x" buttons and the menu's keyboard ring are the component's; the arrows walk the rows, and Escape
  closes.
