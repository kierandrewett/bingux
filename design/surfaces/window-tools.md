# Surface: window tools

The window menu, the not-responding dialog, the display labels, the workspace change label and the first-login card. They replace
`WindowMenu.qml`, `NotRespondingDialog.qml`, `IdentifySurface.qml`, `IdentifyState.qml`, `WorkspaceChangeState.qml`,
`WorkspaceChangeSurface.qml`, `ShellDialog.qml`, `ShellDialogCard.qml` and `FirstLoginIntro.qml` of the Quickshell shell (line numbers
are from `shell/bingux`).

## What the Gnoblin SDK cannot do yet

- **Snap assist** (`SnapAssist.qml`) needs window-drag events (start, update, end, with the pointer) and a call that tiles a
  window into a region. Gnoblin #956 adds both; the plugin has no snap module until it merges. Holding Control to switch between the
  layouts needs the modifier state on those events, which they do not carry.
- **Pad help** (`PadHelpSurface.qml`) needs the request that a tablet pad's `help` button makes. Gnoblin's configuration has the
  action (`pad-button N { action "help" }`, "Ask the plugin to show pad help"), but no hook, event or signal of the SDK carries it
  to a plugin, and the DRM backend announces no pad at all (the toolkit's libinput source drops a pad's events). The request the
  QML card drew was Gnoblin 0.1's `gnoblin.input.pad-help-requested`, which `bingux-statusd` forwarded and no longer does. What a
  plugin needs: an event (or a signal of the `seat`) naming the pad device (id, name, type), the output the pointer is on, its
  buttons with the actions the configuration gives them, its mode groups and its rings, strips and dials. That is new public
  API, so it is Gnoblin's owner's decision; the card waits for it.
- **"Always on Visible Workspace"** (`WindowMenu.qml:98`) is not offered. Evidence (Gnoblin `1e3d93b5f`, the revision `shell/Cargo.toml`
  pins): the one sticky switch is the export `window-state::sticky` (`plugins/window-state/src/exports.rs:278`), which toggles the
  window that has the keyboard (`on_focused`), not a window named by the caller, and nothing reads whether a window is sticky
  (`grep -rn sticky crates/gnoblin/src` finds no `Client`, `ClientState` or `WindowState` member). `window-state::sticky-rule WINDOW
true|false` names a window but only sets a rule's word, which the user's choice overrides, and it too cannot be read back. The menu
  needs a window id and a checked state, so the row waits for a per-window sticky property on the SDK (Gnoblin issue #962). The row is not faked by
  focusing the window and toggling blind: its check mark would be a guess.
  Until then the plugin's menu is one row (36 px) shorter than the QML's, which has "Always on Visible Workspace" between "Always on Top"
  and the rule above "Close".
- **The capability flags** (accepted: `size_hints` and `kind` cover what the tree can say) the QML menu reads (`minimizable`, `maximizable`, `movable`, `resizable`, `closable`;
  `WindowMenu.qml:68-101,134-136`) are not in the tree (no such member in `crates/gnoblin/src/generated/model_api.rs`'s `Client`;
  they were Mutter's `can_minimize` and the like, and only the QML tests' fake window list still sets them). `Facts::can` carries them
  and the rows follow them as the QML did (Hide, Maximize and Close disabled, Move and Resize left out), and `live::can_of` fills the
  two a size hint answers: a window whose least size is its most size cannot be resized or maximised. The other three stay allowed,
  which is what `!== false` gave a window that stated nothing.

## The pieces

| Piece                  | QML                                                             | Component (`bingux_ui::desktop`)              | Logic (`shell/plugins/window-tools`) |
| ---------------------- | --------------------------------------------------------------- | --------------------------------------------- | ------------------------------------ |
| Window menu            | `WindowMenu.qml:103-217`                                        | `desk_menu` with `DeskMenuAt::Point`, compact | `rows`                               |
| Not-responding dialog  | `NotRespondingDialog.qml`                                       | `desk_dialog(..).danger()`                    | `unresponsive`                       |
| Display labels         | `IdentifySurface.qml`, `IdentifyState.qml`                      | `display_label`                               | `identify`                           |
| Workspace change label | `WorkspaceChangeState.qml`, `WorkspaceChangeSurface.qml:41-108` | `workspace_change_card`                       | `workspace`                          |
| First-login card       | `FirstLoginIntro.qml`                                           | `desk_dialog(..)` with `desk_dialog_row`      | `intro`                              |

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
- **Workspace change label**: after a completed workspace change one card, `min(360, output width - 32)` wide, centred along the bottom of
  the output with its bottom edge `dock top + 8 + 16` px up, names the workspace: "Workspace N" (12 px, muted, tabular figures) over the
  name (16 px, semibold), 4 px apart inside 16 px of padding, each elided; radius 24 on the popup fill with both outlines. It is on the
  output of the focused window, else the one it last was on, else the first. Each change replaces the card and restarts a 1200 ms hold
  (a change that names no workspace, or an older sequence, is dropped); it fades in over 160 ms and out over 180 ms along out cubic, and
  appears and goes at once under reduced motion. The card takes no pointer input and never the keyboard, and a screen reader hears
  "Workspace N: name" (`WorkspaceChangeState.qml:9-58`, `WorkspaceChangeSurface.qml:41-108`).
- **First-login card**: 480 px wide, the title "Welcome to Bingux", nine shortcut rows, the buttons Open Settings and Got it, shown once.
  `intro.json` in `$XDG_STATE_HOME/bingux/first-login` records it; a person who already has Bingux files is marked done without seeing it.

## The plugin

`shell/plugins/window-tools` is one native plugin. Turn Gnoblin's `window-menu` and `alerts` off, or two of each answer:

```kdl
window-menu false
alerts false
window-tools {
    path "/path/to/libbingux_shell_window_tools.so"
}
```

The block takes no other key. The workspace change label stands 16 px over the dock's top edge and its padding of 8 (`dockTopFromBottom +
dockPadding + gap * 2`, `shell.qml:334`): the dock publishes the edge (`bingux.dock.edge`, `design/surfaces/dock.md`, "Geometry") and the
label follows it, so a dock of another height moves it; with no dock reporting it is 120 px up. A label that is up keeps its place until it goes.

| Piece                | Trigger                                                                                                      | Drawn as                                                                                                                                  |
| -------------------- | ------------------------------------------------------------------------------------------------------------ | ----------------------------------------------------------------------------------------------------------------------------------------- |
| Window menu          | the compositor's `menu` request (title bar right click), `Alt+space` on the focused window                   | `desk_menu` at `DeskMenuAt::Point`, compact, opened by a root of the output's carrier                                                     |
| Move and resize hint | the menu's Move and Resize, `Alt+F7`, `Alt+F8`; goes when the keyboard mode ends                             | `desk_dialog` with no buttons, a free card 20 px from the output's corner                                                                 |
| Not responding       | a window's `unresponsive` property; Force Quit is the client's `kill`                                        | `desk_dialog(..).danger()`, a free card that takes the keyboard                                                                           |
| Display labels       | export `window-tools::identify` (JSON array of connectors), `identify-hide`                                  | `display_label`, a free card in the middle of each named output                                                                           |
| Workspace change     | a workspace's `shown` signal (Gnoblin's `Workspace::on_shown`), those there are at start and those that join | `workspace_change_card`, a free popup that takes no input, the dock's top edge + 8 + 16 px up from the output's bottom (120 with no dock) |
| First-login card     | once, a second after start; export `window-tools::intro` `show`, `dismiss`, `status`                         | `desk_dialog(..).rows(..)`, 480 px wide                                                                                                   |

The window menu also opens for a request over the export `window-tools::menu` (a JSON payload: `menu_type` `wm`, `window_id` as text
in the compositor's own id, the one `dock::windows` and `window-frames::status` give and the compositor's `menu` request carries, not
the id `gnoblinctl window list` prints; `x` and `y` in global logical pixels; `app` closes the menu and opens none), which
`binguxctl windows menu ID X Y` (the id of `windows list`, mapped through the dock) and
`binguxctl ipc shell windowMenu PAYLOAD` call. It answers `{"ok":true}` or `{"ok":false,"error":TEXT}`: the window is gone, or no
output holds the point. The compositor's own request still falls back to the first output.

The window menu is a panel: when a request opens it the plugin emits `bingux.panel.opened` with `window-menu` (`shell.qml:409`),
and the menu goes when another plugin's panel opens. The carrier of each output asks the popup backend to dismiss the menu
(`EmbedPopups::dismiss_all`) on its next turn. The dialogs, the hint, the labels and the card are not panels: they stay up.

The carrier is a small invisible surface on each output: the menu's popups need a root to grow from, and the outputs come from it.

Move and Resize use the std library's keyboard mode (`move_with_keys`, `resize_with_keys`), which the hint card explains. The QML
started a pointer grab (`window.begin_move`); the keyboard mode works however the row was chosen.

Not-responding keeps the QML's queue (one dialog at a time, Wait lasts until the window answers or closes). A dialog's Force Quit
does not ignore a press in its first half second, as the bundled alert does; the QML had no such guard either.

Each card tells the tools when it is gone (`Hooks::on_close`), however it ended: the tools drop what they hold for it, so a card whose
node the compositor removed leaves no hint, label or introduction that the tools think is still up. The introduction is not recorded
as seen when it goes that way, since nobody answered it, and the not-responding dialog comes again while its window is still hung.

## Tests

`tests/desktop/session/test_window_tools.py`: the menu from a title bar right click and its rows, Escape and an outside press,
Maximize and Restore, Hide, Close, Always on Top, `Alt+space`, the move and resize hints, the dialog with Wait, Force Quit and Escape,
the labels (valid, invalid, unknown connector, the hold), the workspace change label (none at start, place and size against the dock's
top, the hold and the fade, a change replacing the card and restarting the hold, a click under the card reaching the window under it and
the keyboard staying with its window), the first-login card (new person, existing person).

`shell/plugins/window-tools/tests/contract.rs` runs the label against Gnoblin's test compositor: the output it opens on (the focused window's,
the last one, the first), its width on a narrow output, that its node takes no input, that a change replaces the card and a hold that a later
change took over does not end it, that a change that names no workspace shows nothing, and the 160 ms and 180 ms fades (none without
program effects). The state rules (`workspace.rs`) have unit tests.

What is read from the screen is read from the card alone. A card is what differs from a screenshot taken before it came up
(`Card` and `appear` in the test file); its words are read with Tesseract from a crop of it, because Tesseract reads nothing from a
whole output that is mostly flat black, however large the words on it are. A button's words are read from the button's own box,
stretched to dark on light, and the button is found by its fill. Where a card is, how big it is and that it has gone are read from
pixels: the menu is 220 by 276 px and 1 px from the point of its request, slid under the bar's 40 px; the hint is 20 px from the
output's corner; the dialog is 420 px wide and in the middle; the label and the introduction are in the middle too.
The middle is the middle of the output as it is now: the plugin's carrier on each output follows the output's mode and scale changes
(`output_changed`), so a card opened after a mode change is centred on the new size.

A card opens at a guessed size (420 by 160 px) and its root is laid out in the first tick, which says how big the card is. The card draws
nothing until the popup has that size: a picture of the guess is thrown away at once, and the first-login card (480 by about 460 px of
text) cost two pictures, over the turn's 5 ms budget, when both were drawn in one turn. Its picture at the right size is drawn in a turn of
its own, the one after the popup was resized, because a card of nine rows of text takes most of the budget to draw and the turn that opened
the popup has used some of it. `cards.rs` (`Measured`, `Fit`) holds the drawing back and the session test that reads the host's log for
twenty seconds after a new person's start holds the budget.

The window list of `gnoblinctl` carries no maximised or minimised flag, so Maximize and Restore are read from the window's width and
Hide from the output going flat black.

## Parity: the workspace change label

`tests/desktop/parity-workspace-change.py` measures the card in a session and in frames of the QML reference session
(`--reference`). Numbers in logical pixels; the reference output is 1920 x 1080, the plugin session's 1024 x 768.

| What                                   | QML reference (gpu, flat)                 | Plugin (gles, software; dark and light alike) |
| -------------------------------------- | ----------------------------------------- | --------------------------------------------- |
| Card width                             | 362 (360 and the 1 px outline each side)  | 360 (outline not counted)                     |
| Card height                            | 73 (71 and the outline)                   | 71                                            |
| Centre against the output's centre     | 0                                         | 0                                             |
| Bottom edge from the output's bottom   | 119 (120 and the outline)                 | 120                                           |
| "Workspace N" left inset, top offset   | 17, 20                                    | 16, 19                                        |
| Name left inset, top offset            | 17, 40                                    | 17, 38                                        |
| Fill, flat                             | (44, 44, 44)                              | (44, 44, 44)                                  |
| Fill, glass (over the wallpaper/black) | (42, 51, 55) over the reference wallpaper | (38, 38, 38) over black                       |

Differences left: none in the card's size. The QML's `Text` items are whole pixel heights (15 and 20 for 12 and 16 px text), and the
desktop text styles lay a line out by the same whole-pixel rule (`crates/ui/src/line_height.rs`), so the card is 71 tall in both; feat
already drew it so before this branch (the earlier "70" here was an old measurement). The glass fill differs only in what is behind it.
Not captured: 2x. The session's `output apply scale=2` leaves the capture unchanged and the script's capture sees no card, so the 2x
pairs are not made; the component's own embed tests cover 1x and 2x in both schemes. The pairs are in
`~/.cache/bingux-shell-port/parity/workspace-change/` (reference) and the box's `~/parity-wc/` (plugin).

## Status

Written; see the session test results in the commit that added them. Not done: removing the QML (`WorkspaceChange*.qml`, `WorkspaceState.qml` and `tests/workspace-change.py` stay until the shell is cut over), the 12 px margin the
QML's panel window gave a dialog.
