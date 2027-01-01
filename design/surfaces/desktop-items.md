# Surface: desktop-items

The files of the desktop folder, on the desktop of the primary output (or of every output). It is the Gnoblin plugin
`shell/plugins/desktop-items`. The Quickshell shell had no desktop icons (the `Desktop*.qml` files it had were the layout editor
of the bar), so nothing here is ported: the behaviour is the Files app's, and the facts below say where the desktop differs.

## Assumption

The desktop shows the contents of the XDG desktop folder (`xdg-user-dir DESKTOP`, usually `~/Desktop`). The plugin reads
`user-dirs.dirs` itself, so no program starts on the plugin's thread; with no `XDG_DESKTOP_DIR`, or one that names the home
folder, the folder is `~/Desktop`. `folder` in the block and `BINGUX_DESKTOP_DIR` name another.

## Surface per output

| Surface                | Band       | Anchors   | Room                                   | Takes input |
| ---------------------- | ---------- | --------- | -------------------------------------- | ----------- |
| `bingux-desktop-items` | background | all edges | the output less bar and dock (`inset`) | yes         |

It is written after the wallpaper in `config.kdl`, so it stacks above the wallpaper's click catcher and under every window. It
shows on the primary output by default (`outputs "primary"`), or on every output (`outputs "all"`): each output then keeps the
places of its own files. A picture is written for each change of what is on show (a hover, a selection); the surface is the
size of the room it has, so a write costs what any full-output surface costs (`design/shell.md`, "Native plugins").

## What a file is

The plugin mounts `bingux_ui::files::DesktopFolder`, which is the Files app's file view (`FileView`) with its files arranged on a
free grid (`FileView::arranged`). The tile of a file is `file_grid::Tile`, the component the Files app draws in its icon view,
at the grid level named by `icon-size` (64 px by default: 96 px wide tiles, 8 px apart, the name under the icon). Nothing here
draws a tile of its own.

| Fact                | Value                                                                                                                                                                                                      |
| ------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Files shown         | the folder's files and folders, hidden files not, folders first, then by name; read with the Files app's loader                                                                                            |
| A `.desktop` file   | that names an application (`Type=Application`) is drawn as the application: its `Icon=` in the tile's picture and its `Name=` as the caption. Any other file is a file                                     |
| Change from outside | the loader follows the folder with inotify: a file added, removed or renamed by another program shows at once                                                                                              |
| Selection           | click, Ctrl and Shift click, the rubber band (Ctrl or Shift adds), Ctrl+A, arrow keys (the nearest tile that way), Home and End, a typed name jumps to it                                                  |
| Open                | a double click or Enter: a launcher through the launcher the dock uses (`bingux-helper launch-application`, given the launcher's path; `--notify-errors` reports a failure), anything else with `xdg-open` |
| Item menu           | the Files app's menu for a file (open, open with, cut, copy, rename, Move to Trash, compress, properties); Shift adds Delete permanently                                                                   |
| Rename, delete      | F2 renames in place; Delete moves to the Trash, Shift+Delete deletes after asking; Ctrl+Z undoes                                                                                                           |
| Drag                | a drag moves the selected tiles by whole cells; a tile let go on a folder moves the files into it; Ctrl copies                                                                                             |
| Empty desktop       | a left press clears the selection and starts a rubber band; a right press asks the wallpaper for the desktop menu (below)                                                                                  |

What the Files app does and a desktop does not: no list, no zoom (Ctrl+wheel and Ctrl+plus do nothing), no scrolling, no
status pill and no focus ring around the whole screen.

## Places

A file has a cell, `(column, line)`, on a grid of cells the size of a tile, 8 px clear of the edges. The places are kept in
`$XDG_STATE_HOME/bingux/desktop-items.json` (`BINGUX_DESKTOP_STATE` names another), by file name and by output (`primary`, or the
connector with `outputs "all"`). A file with no place takes the first free cell going down the first column, then the next, and
the view tells the plugin once the folder is read whole, so the place is kept. A remembered cell that does not fit the screen
(a smaller one) or is taken by an earlier file shows the file in the nearest free cell and is not forgotten. Dropping tiles on
empty desktop puts them in the cells under them, a group keeping its shape and held inside the grid; a tile that would land on
another file takes the nearest free cell.

## The empty desktop's menu

The wallpaper owns the desktop menu (`design/surfaces/wallpaper.md`). A right press on the empty part of this surface is a press
the wallpaper's catcher no longer hears, so the plugin says `bingux.desktop.menu` (the output's connector, x and y on it) and the
wallpaper opens its menu there, as if the press had reached it. `bingux_shell_host::desktop` holds the event.

## Applications dropped from the dock

The dock lifts a tile out of its row as the pointer leaves it (`lift` 1, 52 px from the row). Let go above the dock's surface,
an app with a desktop entry is not reordered: the dock says `bingux.desktop.drop-app` (the desktop file's id, x and y on the
desktop) and this plugin copies the entry's file into the folder under the same name (so a `DBusActivatable` entry keeps its bus
name), executable, in the cell under the drop. An app that already has its launcher there is moved to that cell. The
application search results do not carry a drag today; they would say the same event.

## Keyboard

A surface is given the seat's keyboard while its content wants it (`Content::wants_keyboard`). This one wants it from the first
press on the desktop, so the arrow keys, Enter, F2 and Delete work; a window the person goes to takes it as any click on a
window does, and a press on the desktop takes it back (`design/shell.md`, "Decisions"). It is not taken before the first press.

## Configuration

`desktop-items { path ...; prefix ...; outputs "primary"|"all"; icon-size 48|64|96|128|192; folder "/path" }`. `prefix` is where
the launcher helper is found (`<prefix>/libexec/bingux/shell`), as for the dock. Environment: `BINGUX_DESKTOP_DIR`,
`BINGUX_DESKTOP_STATE`, `BINGUX_REDUCED_MOTION`, and the launcher's `BINGUX_APP_LAUNCHER_HELPER`, `BINGUX_HELPER_DIR`.

## Differences and limits

- The name of a launcher on the desktop is its `Name=`; renaming it (F2) renames the file, which shows as the file's name while
  the field is open and does not change the caption.
- A name under a tile is drawn in the Files app's ink, which is the shell's text colour, over whatever the wallpaper is.
- Items stay under the room of the bar and the dock as they are laid out when the surface is made; a change of the dock's size
  moves the surface and the cells with it.
- Test coverage: `shell/plugins/desktop-items/tests/contract.rs` (the surface, a double click, places, a drag, the menu, a drop)
  and `tests/desktop/session/test_desktop_items.py` (the same with real input on the software and GLES renderers, and the
  pixel comparison with the Files app's icon view).
