# Surface: sidebar

The edge sidebar: a panel docked to the left, top or right edge of the bar's output, with six switchable panels (Terminal,
Notes, System, Calendar, Media, Tasks). It is the Gnoblin plugin `shell/plugins/sidebar`; it replaces `TerminalSidebar.qml`,
`Sidebar*.qml`, `NotesContextMenu.qml` and `NotesSlashMenu.qml` of the Quickshell shell (file and line numbers below are from
`shell/bingux`, which stays until the removal step). Where the QML and the older docs disagree, the QML is what the plugin does.

## Open and close

| Trigger              | What it does                                                                                                                                                                                                                   | QML                                |
| -------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ---------------------------------- |
| Edge drag            | the pointer rests 300 ms on the middle 40% of the edge, a pill shows; press the strip or the pill and drag inward 6 px; a release of 150 px opens                                                                              | `TerminalSidebar.qml:319-364,1116` |
| A click, no drag     | pulses the pill twice (scale and accent); never opens                                                                                                                                                                          | `:265-288`                         |
| `sidebar::open` etc. | exports of the plugin, for shortcuts and scripts (`gnoblinctl plugin call sidebar::toggle`): `open`, `hide`, `toggle`, `select ID`, `edge NAME`, `status` (`popout` and `dock` answer that there is no pop-out, see "Pop-out") | `:586-647`                         |
| Ctrl+Shift+F12       | closes it while the panel has the keyboard. The plugin claims the chord from the compositor only while the sidebar is open and no window has the keyboard, so a window that has it gets the chord (see "A gap in Gnoblin")     | `:900-904`                         |
| Start-up             | opens again when `wasOpen` was saved and `desktop.sidebar` is on                                                                                                                                                               | `:426-432`                         |
| Closes               | a release under 150 px, `hide`, a fullscreen window on the output, `desktop.sidebar` off, an edge change (closes, then opens on the next turn)                                                                                 | `:195-203,451-458,539-564`         |

`sidebar::status` answers the JSON the QML's `status()` answered (`:612-646`), so a test reads the same keys.

## Output and layers

The sidebar exists on the primary output only, the one the top bar is on (`shell.qml:169`, `design/shell.md`).

| Surface                 | Band    | Size                                                             | Placement                                                                                                                 | Input                                          | QML          |
| ----------------------- | ------- | ---------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------- | ------------ |
| `bingux-sidebar`        | overlay | extent x height (side), width x extent (top)                     | at its edge, below the bar for the top edge; slides by its offset; clipped to the output (below the bar for the top edge) | the whole panel, none while input is suspended | `:649-704`   |
| `bingux-sidebar-edge`   | overlay | 8 (24 open, 2 fullscreen) x 40% of the edge                      | on the edge, `handleOffset` in from it                                                                                    | the strip                                      | `:1132-1164` |
| `bingux-sidebar-pill`   | overlay | 24x72 (72x24)                                                    | follows the pointer along the edge                                                                                        | none: it draws                                 | `:1188-1239` |
| `bingux-sidebar-grab`   | overlay | 16x72 (72x16)                                                    | the part of the pill's window the strip does not cover                                                                    | the pill's press                               | `:1206-1211` |
| `bingux-sidebar-corner` | overlay | (corner + 1) square, two of them                                 | where the panel's edge meets the bar                                                                                      | none                                           | `:936-969`   |
| `bingux-sidebar-line`   | overlay | 1 px by the panel's length (top: width less two corners by 1 px) | 1 px outside the panel's edge, from below the corner join; slides with the panel; clipped like it                         | none                                           | `:705-715`   |

- While the capture selector is open the sidebar is suspended (`shell.qml:170`, `inputSuspended: captureTool.opened`): the panel's
  input region is empty (`TerminalSidebar.qml:667-668`), it takes no keyboard (`:678`), and the pill and the edge sensor are
  not there (`:1135,1193`). The plugin follows `bingux.panel.opened` and `bingux.panel.closed` for the panel `capture`
  (`bingux_shell_host::panels::follow`) and calls `Core::set_suspended`; `bingux.capture.state` carries the capture's phase
  (countdown, recording) and not whether the selector is up, so it is not the signal.
- The QML panel is an output-sized transparent window with the content sliding inside it. A buffer that large would have to be
  written whole for every frame of the slide, so the plugin's panel is a buffer node of the panel's own size that the host
  moves (`Handle::set_surface_offset`), inside a frame that clips it (`SurfaceSpec::clip`, a margin: the output, or the output
  below the bar for the top edge). Nothing is drawn again while it slides.
- Extent: side edges `max(250, drag or min(floor(0.3 W), round(W * widthFraction)))`; top `drag or round(H * heightFraction)`;
  a drag reaches `floor(0.3 W)` or `H - 32` at most (`:260-263,660`).
- The 1 px outer line and the 1 px inner divider run from `32 + corner` down the side that faces the desktop (`:705-724`); the
  panel is the bar's glass (`barBackground`, 50% over a blur; flat and opaque without blur).
- The corner join is the concave outside of the desktop's rounded corner (`ShellCorner.qml`), `round(36 * min(1, shown /
maximum))` px, none in a fullscreen window. It is painted by the plugin (`art.rs`), not by bingux-ui, because only this
  surface has it.

## The other surfaces: the remaining desktop area

The sidebar reserves the room it covers (`exclusiveZone = round(extent * reveal)`, `:663`), and the bar, the dock, the OSD and the
toasts are centred in what is left (`README.md:298-299`, `docs/desktop-shell.md`).

**What Gnoblin does with the zone.** `desks.reserve` sets the monitor's `reserved` strips; the `safe-areas` plugin takes them off
the area windows use. Layer surfaces and plugin nodes "stay where their programs put them" (`docs/guides/safe-areas.md`): Gnoblin
moves no plugin surface for a reserved strip. So there is no double count to avoid, as there is under sway, where the Top layer
is arranged inside an area the Overlay zone has already shrunk (the reference captures show the bar centred at 384 and not
672 for that reason). Each surface that wants to sit in the remaining area is told the insets and places itself.

The sidebar emits `bingux.sidebar.inset` (output connector, left, right, top, bottom, corner size, in logical pixels) on every frame
the insets change, and once when a plugin asks with `bingux.sidebar.request`. The host does the general part
(`shell/host/src/inset.rs`): `inset::follow` keeps the numbers per output, and a surface made with `SurfaceSpec::inset` is laid out in
its output less them (its content is told its new size). The room reserved with the compositor is not touched. The top bar, the OSD and
the toasts use it; the bar's divider stops short of the corner join and a sidebar along the top hides it. The dock takes the same two
lines (see "The dock"). `tests/desktop/session/test_sidebar.py` asserts the bar's and the dock's rectangles while the sidebar is open
on each edge.

## The panel's tree

`ui.rs` draws the panel: the bar's glass, the 1 px inner divider along the edge that faces the desktop (from `32 + corner` down;
the top panel's runs between two corners), the 32 px header with the content picker (icon, label, chevron, a bar pill: 6 px of
padding, selected while the menu is open) and the viewport 8 px below it and 16 px from the sides. The content menu (`menu.rs`) is a
popup card of the shell's menu look, 272 px wide (the lower bound of the QML's width formula, which throws a ReferenceError there; no
shot of the open menu exists to settle it): one 36 px row per panel offered (16 px corner, 2 px apart, the current one on the elevated
surface), a rule, the label "Sidebar position" (12 px DemiBold, muted) and a 40 px segmented rail with one panel icon turned to each
edge, then a last rule. It opens 4 px under the picker, kept 8 px from the output's sides and above the dock's room, and closes on a
second press, an outside press, a choice or an edge change. Down and Up move through the rows and wrap (the first Down lands on the first row, the first Up on the last), Return and Space choose the row, as `MenuNavigator.qml` does (`TerminalSidebar.qml:985-1014`); the row the keys are on takes the chosen row's fill.

## Pop-out

The QML popped the sidebar out into a floating window (`detached`, `popout`, `dock`). A plugin cannot make a normal window, so the
plugin does not build it: the pop-out row is not in the menu, the exports answer that there is none, and a saved `detached` is read as
docked. Options for the owner:

| Option                                                                             | What it takes                                                                                         | Trade-offs                                                                                                                                                                   |
| ---------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| A bingux-ui app process the plugin starts, which the terminal or note is handed to | A process with a window of its own; the note's text and the terminal's PTY cross the process boundary | A real window the user can tile and move; the running shell must be handed over (a PTY fd) or restarted, an unfinished note must be copied; two processes to keep consistent |
| No pop-out                                                                         | Nothing                                                                                               | The sidebar is only docked; users who popped a terminal out lose that                                                                                                        |

## Panels

Every panel is drawn through bingux-ui and made by `bodies.rs` the first time it is shown while the sidebar is open.

| Panel    | Made from                                                                                                                                     | Keeps                                                                                                                                                                                         |
| -------- | --------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Terminal | `bingux_ui::terminal` (the `terminal` feature is on for this plugin only): `$SHELL` in the home directory, accessible name "Sidebar terminal" | the shell runs while the panel is hidden or the sidebar is closed                                                                                                                             |
| Notes    | `bingux_ui::rich_editor`: placeholder "Write a note… Type / for commands"                                                                     | `sidebar-notes.ini` `note` (Markdown), the newest text written off the plugin's thread                                                                                                        |
| System   | the metrics popup's performance page (`bingux-shell-panes`, shared with the top bar), filling the panel                                       | `sidebar-system.ini` `range` (`1m` or `5m`)                                                                                                                                                   |
| Calendar | the calendar popup's body (`bingux-shell-panes`) in a scrolling box, 8 px from the viewport's sides                                           | nothing                                                                                                                                                                                       |
| Media    | `media.rs`: one card for each player of Gnoblin's `media` service (art, title, artist, seek bar, transport), or "Nothing is playing"          | nothing                                                                                                                                                                                       |
| Tasks    | `tasks.rs`: `sidebar-tasks.ini`'s `items` (a JSON array of `{text, done}`; an entry that is not one is dropped on load)                       | the list; a row is 48 px or more with the 18 px check, the text and a delete button while the pointer is over it; the footer says "All done" or "N remaining"; an empty list shows "No tasks" |

The terminal and the note take the keyboard when the sidebar opens with them on show and when they are chosen (`focusContent`);
a click in either focuses it as well.

**Shared monitor and calendar.** The views, the model they read and the workers that feed them (the metrics feed, the calendar
service, the service lister, the process helper) are one crate, `shell/panes`; the top bar's popups and this plugin each make a
`Desk` of their own and answer the views' `Actions` with the surfaces they have (a popup to resize there, nothing to resize
here). The sidebar's desk starts when the System or Calendar panel is first shown, so a sidebar that never shows them reads
nothing. The QML shared one metrics feed between the bar and the sidebar; two plugins cannot share a process-local feed, so each
reads the same socket. What differs from the QML: the monitor is the popup's page rather than a `compact` flavour of it.

**Media.** The service is read every second, which is also what moves the seek bar. A cover is drawn when the player names a
`file://` path, or a web address: that is fetched once, on a thread of its own (`covers.rs`, `ureq`, as the workspace's other crates fetch), into `$XDG_CACHE_HOME/bingux/covers`,
and drawn from the file once it is there (the fallback glyph shows meanwhile and when the fetch fails). The cache keeps the twelve addresses
asked for last, as `AlbumArtCache.capacity` does. A new cover fades in over the old one in 220 ms along a straight line
(`Artwork::cross_fade`; `AlbumArtwork.qml`, `Theme.mediaArtMotion`). Each picture has an opacity of its own: the newest runs to 1, every one under it to 0, each from where it stands. A cover that comes while another is fading in therefore comes in over what is on screen, and the pictures under it carry on down from their opacity (`AlbumArtwork.qml` instead lets the running fade finish and then loads the latest cover). A player that names a cover opens its card with the art as wide as the card (`SidebarMedia.qml:46` binds `artworkExpanded` to `trackArtUrl.length > 0`), the title and the controls moving down by the art and 8 px; a press on the art folds it to its 48 px tile and opens it again, which ends the binding as `toggleArtwork` does. The art and the card follow over 280 ms along in-out cubic (`DeskMotion::MediaExpand`; `MediaControls.qml:109-114`). A cover that arrives later expands the card the same way. The skip buttons
seek ten seconds for a track longer than ten minutes (the QML's other tests for a video player are not ported).

Each panel's content is made the first time it is shown while the sidebar is open and then kept: closing, switching and
popping out keep the note being typed, the task draft and the running shell (`docs/sidebar-loading.md`, `:140-161`).

## Preferences

`desktop.sidebar`, `desktop.sidebar_edge`, `desktop.layout.sidebar` and `desktop.dock` of `bingux.toml` (read through
`bingux-config`, watched for changes), `BINGUX_REDUCED_MOTION=1` and `BINGUX_SOFTWARE_RENDERING`. The state it remembers is the
QML's own files: `~/.config/bingux/sidebar.ini` (`wasOpen`, `detached`, `edge`, `contentType`, `widthFraction`, `heightFraction`),
`sidebar-notes.ini`, `sidebar-tasks.ini` and `sidebar-system.ini`. The `config.kdl` block takes only `path`.

## Tooltips

The QML sidebar's own files have none: `TerminalSidebar.qml`, `SidebarTasks.qml`, `SidebarMedia.qml`, `SidebarMonitor.qml` and `SidebarCalendar.qml` hold no `ToolTip` (a search for `ToolTip` and `tooltip` finds nothing). The tooltips a person sees come from shared components, and both kinds are here. A table row of the System panel (a storage volume, a process, a service) asks for the bar's tooltip card through `row_tip`: the card is the one the top bar uses (`shell/panes/src/tooltip.rs`, driven by `shell/panes/src/tips.rs`), a card of its own that the panel's edge does not cut, 8 px under the row or over it, with the same 500 ms delay and one second of warmth. The sidebar gives it the row's place in the output (the panel's position, slide included, is `Parts::panel_origin`) and takes the tooltip away when the sidebar closes or another panel comes. The Media panel's transport buttons, art and seek bar draw their own tips inside the panel, as `MediaControls.qml` does.

## The dock

The dock follows the sidebar's room the way the OSD does (`shell/plugins/osd/src/lib.rs:103,192`): its pill and its hit strip are made with `spec.inset = true`, and `bingux_shell_host::inset::follow` runs once when the surfaces are made. The event is `bingux.sidebar.inset` (connector, left, right, top, bottom, corner), and `bingux.sidebar.request` asks for the numbers again. The dock's model lays itself out in the area the sidebar leaves (`Insets::area` of the output): its icon size is worked out from that width and its strip is centred in it, as the QML dock's layer shrinks by the sidebar's inset. Its tooltip, menus and folder card keep to the whole output.

## A gap in Gnoblin: modifier state

The panel cannot read the modifiers of a key it hears. A chord such as Ctrl+Shift+F12 is therefore claimed from the compositor, which matches it against its own modifier state, and the claim is switched on and off to follow who has the keyboard. What a plugin is given, as of this change:

- `InputEvent` (the input filter's event, `gnoblin-core` `hooks.rs`) carries `kind`, `device`, `output`, `time_us`, `code`, `state`, `x`, `y`, `pressure`, `tool`, `source`, `flags`, `steps_x`, `steps_y`, `scale`, `angle`, `name` and `keysym` (the first-level symbol of the key). It has no modifier mask.
- The tree `key` event a node hears has `key`, `text` and `pressed` (`EventFields`). It has no modifiers.
- The seat has no modifiers property (`seat.toml` lists `focus`, `screen`, `pointer_x`, `pointer_y` and others). The only modifier text a plugin receives is the `modifiers` string of `pointer_chord`.

The host (`shell/host/src/input.rs`) keeps the modifiers by watching the modifier keys' own events. A virtual keyboard that sets its modifiers with the seat's modifier state (the `zwp_virtual_keyboard_v1` `modifiers` request, which `wtype` uses) sends no such events, so a node sees the F12 with no Control or Shift. A modifier mask on the tree `key` event would let any surface read a chord itself and the claim could go. That is new public API and the owner's decision.
