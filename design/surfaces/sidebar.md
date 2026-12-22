# Surface: sidebar

The edge sidebar: a panel docked to the left, top or right edge of the bar's output, with six switchable panels (Terminal,
Notes, System, Calendar, Media, Tasks). It is the Gnoblin plugin `shell/plugins/sidebar`; it replaces `TerminalSidebar.qml`,
`Sidebar*.qml`, `NotesContextMenu.qml` and `NotesSlashMenu.qml` of the Quickshell shell (file and line numbers below are from
`shell/bingux`, which stays until the removal step). Where the QML and the older docs disagree, the QML is what the plugin does.

## Open and close

| Trigger              | What it does                                                                                                                                                                | QML                                |
| -------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------- |
| Edge drag            | the pointer rests 300 ms on the middle 40% of the edge, a pill shows; press the strip or the pill and drag inward 6 px; a release of 150 px opens                           | `TerminalSidebar.qml:319-364,1116` |
| A click, no drag     | pulses the pill twice (scale and accent); never opens                                                                                                                       | `:265-288`                         |
| `sidebar::open` etc. | exports of the plugin, for shortcuts and scripts (`gnoblinctl plugin call sidebar::toggle`): `open`, `hide`, `toggle`, `select ID`, `edge NAME`, `popout`, `dock`, `status` | `:586-647`                         |
| Ctrl+Shift+F12       | closes it while the panel has the keyboard                                                                                                                                  | `:900-904`                         |
| Start-up             | opens again when `wasOpen` was saved and `desktop.sidebar` is on                                                                                                            | `:426-432`                         |
| Closes               | a release under 150 px, `hide`, a fullscreen window on the output, `desktop.sidebar` off, an edge change (closes, then opens on the next turn)                              | `:195-203,451-458,539-564`         |

`sidebar::status` answers the JSON the QML's `status()` answered (`:612-646`), so a test reads the same keys.

## Output and layers

The sidebar exists on the primary output only, the one the top bar is on (`shell.qml:169`, `design/shell.md`).

| Surface                 | Band    | Size                                         | Placement                                                                                                                 | Input                                          | QML          |
| ----------------------- | ------- | -------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------- | ------------ |
| `bingux-sidebar`        | overlay | extent x height (side), width x extent (top) | at its edge, below the bar for the top edge; slides by its offset; clipped to the output (below the bar for the top edge) | the whole panel, none while input is suspended | `:649-704`   |
| `bingux-sidebar-edge`   | overlay | 8 (24 open, 2 fullscreen) x 40% of the edge  | on the edge, `handleOffset` in from it                                                                                    | the strip                                      | `:1132-1164` |
| `bingux-sidebar-pill`   | overlay | 24x72 (72x24)                                | follows the pointer along the edge                                                                                        | none: it draws                                 | `:1188-1239` |
| `bingux-sidebar-grab`   | overlay | 16x72 (72x16)                                | the part of the pill's window the strip does not cover                                                                    | the pill's press                               | `:1206-1211` |
| `bingux-sidebar-corner` | overlay | (corner + 1) square, two of them             | where the panel's edge meets the bar                                                                                      | none                                           | `:936-969`   |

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

The sidebar emits `bingux.sidebar.inset` (output connector, left, right, top, corner size, in logical pixels) on every frame the
insets change, and once when a plugin asks with `bingux.sidebar.request`. The top bar narrows by the left and right insets and insets its
divider by the corner size on that side; the dock and the OSD centre in the remaining width; the notification toasts keep inside
it. `tests/desktop/session/test_sidebar.py` asserts the bar's and the dock's rectangles while the sidebar is open.

## Panels

Each panel's content is made the first time it is shown while the sidebar is open and then kept: closing, switching and
popping out keep the note being typed, the task draft and the running shell (`docs/sidebar-loading.md`, `:140-161`).

## Preferences

`desktop.sidebar`, `desktop.sidebar_edge`, `desktop.layout.sidebar` and `desktop.dock` of `bingux.toml` (read through
`bingux-config`, watched for changes), `BINGUX_REDUCED_MOTION=1` and `BINGUX_SOFTWARE_RENDERING`. The state it remembers is the
QML's own files: `~/.config/bingux/sidebar.ini` (`wasOpen`, `detached`, `edge`, `contentType`, `widthFraction`, `heightFraction`),
`sidebar-notes.ini`, `sidebar-tasks.ini` and `sidebar-system.ini`. The `config.kdl` block takes only `path`.
