# Surface: window tools

The window menu, the not-responding dialog, the display labels and the first-login card. They replace `WindowMenu.qml`,
`NotRespondingDialog.qml`, `IdentifySurface.qml`, `IdentifyState.qml`, `ShellDialog.qml`, `ShellDialogCard.qml` and
`FirstLoginIntro.qml` of the Quickshell shell (line numbers are from `shell/bingux`).

## What the Gnoblin SDK cannot do yet

- **Snap assist** (`SnapAssist.qml`) needs window-drag events (start, update, end, with the pointer and modifiers) and a way to
  offer snap targets. The SDK has neither.
- **Pad help** (`PadHelpSurface.qml`) needs a tablet-pad help request from the compositor. The SDK has none.
- **"Always on Visible Workspace"** in the window menu needs a per-window sticky flag. The SDK has none, so the row is left out.
- The capability flags the QML menu reads (`minimizable`, `maximizable`, `movable`, `resizable`, `closable`) are not in the tree:
  every row is as if the window allows it.

## The pieces

| Piece                  | QML                                | Component (`bingux_ui::desktop`)                | Logic (`shell/plugins/window-tools`) |
| ---------------------- | ---------------------------------- | ----------------------------------------------- | ------------------------------------ |
| Window menu            | `WindowMenu.qml:103-217`           | `desk_menu` with `DeskMenuAt::Point`, compact   | `rows`                               |
| Not-responding dialog  | `NotRespondingDialog.qml`          | `desk_dialog(..).danger()`                      | `unresponsive`                       |
| Display labels         | `IdentifySurface.qml`, `IdentifyState.qml` | `display_label`                         | `identify`                           |
| First-login card       | `FirstLoginIntro.qml`              | `desk_dialog(..)` with `desk_dialog_row`        | `intro`                              |

Facts of each, from the QML:

- **Window menu**: opens at the point of a compositor `menu` request, 1 px clear of it, flipped to the other side near an edge; the
  rows are Hide or nothing, Maximize or Restore, Move, Resize (not when maximised), a separator, Always on Top (checked while above),
  Move to Workspace Left and Right, Move to Monitor Up, Down, Left and Right (the nearest output in a 45 degree cone), a separator, Close.
  It opens in 80 ms and closes in 120 ms (`WindowMenu.qml:16`, `ShellPopup.qml:158-169`).
- **Not-responding dialog**: 420 px wide, title `"<title, else app id, else This application>" is not responding`, the body "You can wait for it to
  respond, or force it to quit. Unsaved work in this application is lost.", the buttons Wait and Force Quit (a danger tone), the keyboard on
  Wait, Escape waits. The windows are taken in order of their ids; Wait lasts until the window answers or closes.
- **Display labels**: a 96 px number over the connector's name on a card of radius 24, in the middle of each output the request names;
  numbers follow the request; they fade in over 160 ms and out over 180 ms and go after 5 s, on a request for a hide or when the outputs change.
  A request is a JSON array of 1 to 16 distinct connector names of letters, digits, `.`, `_` and `-`.
- **First-login card**: 480 px wide, the title "Welcome to Bingux", nine shortcut rows, the buttons Open Settings and Got it, shown once.
  `intro.json` in `$XDG_STATE_HOME/bingux/first-login` records it; a person who already has Bingux files is marked done without seeing it.

## Status

Done and committed: the components (`desk_dialog`, `desk_dialog_row`, `display_label`, `PopupChrome::dialog`, `PopupChrome::display_label`),
the pure logic of the four pieces above with unit tests, and the host's support for window views and `chrome_look`.

Not done: the `window-tools` plugin itself (the surfaces per output that carry the menu's popups, the centred dialog and label cards sized
from their layout, the compositor wiring for `menu` requests, `unresponsive` and the identify and intro exports), the component pixel
tests and taxonomy entries for the new components, session scenarios, parity shots, and removing the QML. The QML files are therefore still
in place.
