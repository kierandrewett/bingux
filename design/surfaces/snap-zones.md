# Surface: snap-zones

Snap assist: while a window is dragged, the places a drop tiles it to, and a card of layouts. It is the Gnoblin plugin
`shell/plugins/snap-zones`; it replaces `SnapAssist.qml` and `SnapLayouts.js` (file and line numbers below are from
`shell/bingux`). `import-snap-layouts.py` is not ported, see "Not ported".

## What Gnoblin does and what the plugin does

The QML shell had to ask Mutter for each drag (`ShortcutSession.trackWindowDrag`) and to offer snap targets before a drop
(`snap-offer`). Gnoblin needs neither, so the split is:

| Gnoblin (`window_state`, `client_state`)                                                               | The plugin                                      |
| ------------------------------------------------------------------------------------------------------ | ----------------------------------------------- |
| Tells every plugin of each move of a window: `move_started`, `move_updated` and `move_ended`           | Decides what the pointer is on, shows it        |
| `client_state.snap_to_region`: tiles a window to a share of the work area, less room each side         | Calls it (or `window_state.maximise`) on a drop |
| Plays every snap and maximise as one cancellable motion; keeps a snap's share when the work area moves | Draws the marks, the highlight and the card     |

The signals come from the one place every move goes through (a `DragRule::Move`), so a titlebar drag, a `Super` drag, a client's own
`move` request and `begin_move` are told the same way. The plugin sets `window-state { edge-tiling false }` (in
`gnoblin/bingux.kdl`) because the edges below are its own.

Control is not in the signals. Gnoblin does not publish the seat's modifiers, so the plugin watches the seat's keys
(`Seat.observe(id, "keys")`, which takes nothing from anyone) and reads Control from the key events. A drag that begins with Control
already held sees it from the first key event after.

## Regions (`SnapLayouts.js`, `SnapAssist.qml:61-93`)

A region is a rectangle the pointer must be in (`hit`) and what a drop there does. [`layouts.rs`](../../shell/plugins/snap-zones/src/layouts.rs)
is the port; its tests hold each number.

| Region                                    | `hit`                                                                   | A drop                     |
| ----------------------------------------- | ----------------------------------------------------------------------- | -------------------------- |
| Left or right edge                        | band of `min(28, w/8, h/8)` along the monitor edge, between the corners | the left or right half     |
| Each corner                               | the band along both edges, `min(120, w/4, h/4)` long                    | that quarter               |
| Top edge                                  | band along the top, between the corners                                 | maximises                  |
| A tile of a layout in the card            | the tile inside its 104 x 60 miniature                                  | that tile of the work area |
| With Control, a tile of the active layout | the tile's share of the work area                                       | that tile                  |

A tile's rectangle is the share of the work area, `outer-gap` from an edge of the area and `inner-gap / 2` from a neighbour
(`SnapLayouts.target`), at whole pixels. The plugin gives Gnoblin the share and the four rooms (`snap_region`), so the window tiles to the
same share when a bar comes or goes.

## What shows (`SnapAssist.qml:306-488`)

Every piece is a free popup of the host (nothing catches a click for it, `input false`), drawn by the compositor where it can be:
a node's corner radius, fill and border are effects, and opacity, place and size are timed writes, so the pointer never waits for a
frame of a motion.

| Piece              | Look                                                                                                                 | Motion                                                                               |
| ------------------ | -------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------ |
| Corner marks (4)   | two accent bars, 28 long, 3 thick, 8 in from the corner of the work area                                             | opacity 0.65, 0.25 over a region, 0 off a drag or with Control; 160 ms out cubic     |
| Highlight          | the region's target; accent at 0.18, 2 px accent at 0.8 border, radius 20                                            | opacity 160 ms in, 120 ms out; one 220 ms move of all four edges between regions     |
| Outlines (Control) | each tile of the active layout; popup surface at 0.25, 1 px outline, radius 20                                       | fade 160 ms                                                                          |
| Small bar          | 56 x 5, muted, at the top of the card's place                                                                        | opens to 76 x 18 and fades while the card opens (170 ms), reverses on close (130 ms) |
| Card               | the popup chrome (radius 20, outline, shadow, blur), a miniature for each layout, 12 px in; 104 x 60, 116 x 80 apart | opens from scale 0.96 and opacity 0 over 170 ms, closes over 130 ms                  |
| A miniature's tile | 4 px radius, `elevated` fill and `outline` border; accent for both on the selected one                               | none                                                                                 |

The card opens when the pointer is within 56 x 18 px of the small bar and stays open while it is inside the card and 48 px round
it (`pillTrigger`, `reach`). Nothing shows until the window has moved 8 px. A move onto another monitor starts over.

Reduced motion, and a renderer with no blur, make every duration 0, as the QML does.

## Keyboard (`Super+z`, `SnapAssist.qml:226-248`)

Opens the card for the focused window as a menu: it takes the keyboard, a click outside ends it, and Escape closes it. Right, Down and
Tab select the next tile, Left, Up and Shift+Tab the one before, Return tiles the window to the selected tile, and the pointer
over a tile selects it (a click chooses it). The chosen layout is remembered.

## Preferences

`inner-gap`, `outer-gap` and `key` are in the plugin's block of `config.kdl` (`gnoblin/bingux.kdl`). The layouts and `activeLayout` are
`layouts` and `activeLayout` of `bingux/snapping.ini`, the file the QML wrote; only `activeLayout` is written.

## Differences from the QML

- A drag of a maximised window is not special-cased: Gnoblin floats it under the pointer when the drag starts, so snap assist treats it as any move.
- The QML's `innerGap` and `outerGap` came from `snapping.ini`; they are settings of the block now.

## Not ported

- `import-snap-layouts.py`, the one-time read of a previous tiling extension's settings. It was an import of another program's
  data for one person's first start; `layouts` of `snapping.ini` takes the same JSON.
- The error notification of `onFailed`: a window that cannot be tiled is logged.
