# Surface: window tools

The window menu, the not-responding dialog, the display labels, the workspace change label and the first-login card. They replace
`WindowMenu.qml`, `NotRespondingDialog.qml`, `IdentifySurface.qml`, `IdentifyState.qml`, `WorkspaceChangeState.qml`,
`WorkspaceChangeSurface.qml`, `ShellDialog.qml`, `ShellDialogCard.qml` and `FirstLoginIntro.qml` of the Quickshell shell (line numbers
are from `shell/bingux`).

## What the Gnoblin SDK cannot do yet

- **Snap assist** (`SnapAssist.qml`) needs window-drag events (start, update, end, with the pointer and modifiers) and a way to
  offer snap targets. The SDK has neither.
- **Pad help** (`PadHelpSurface.qml`) needs the request that a tablet pad's `help` button makes. Gnoblin's configuration has the
  action (`pad-button N { action "help" }`, "Ask the plugin to show pad help"), but no hook, event or signal of the SDK carries it
  to a plugin, and the DRM backend announces no pad at all (the toolkit's libinput source drops a pad's events). The request the
  QML card drew was Gnoblin 0.1's `gnoblin.input.pad-help-requested`, which `bingux-statusd` forwarded and no longer does. What a
  plugin needs: an event (or a signal of the `seat`) naming the pad device (id, name, type), the output the pointer is on, its
  buttons with the actions the configuration gives them, its mode groups and its rings, strips and dials. That is new public
  API, so it is Gnoblin's owner's decision; the card waits for it.
- **"Always on Visible Workspace"** in the window menu needs a per-window sticky flag. The SDK has none, so the row is left out.
- The capability flags the QML menu reads (`minimizable`, `maximizable`, `movable`, `resizable`, `closable`) are not in the tree:
  every row is as if the window allows it.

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
    dock-clearance 104   // logical pixels from the bottom edge to the top of the dock, default 104
}
```

`dock-clearance` is the key the OSD and the search take: the workspace change label stands 16 px above it. The dock plugin does not publish
its top edge (it is a constant in each plugin that needs it, see `design/shell.md`, "Unported behaviours"), so the label does not follow a
dock of another height.

| Piece                | Trigger                                                                                                      | Drawn as                                                                                                             |
| -------------------- | ------------------------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------- |
| Window menu          | the compositor's `menu` request (title bar right click), `Alt+space` on the focused window                   | `desk_menu` at `DeskMenuAt::Point`, compact, opened by a root of the output's carrier                                |
| Move and resize hint | the menu's Move and Resize, `Alt+F7`, `Alt+F8`; goes when the keyboard mode ends                             | `desk_dialog` with no buttons, a free card 20 px from the output's corner                                            |
| Not responding       | a window's `unresponsive` property; Force Quit is the client's `kill`                                        | `desk_dialog(..).danger()`, a free card that takes the keyboard                                                      |
| Display labels       | export `window-tools::identify` (JSON array of connectors), `identify-hide`                                  | `display_label`, a free card in the middle of each named output                                                      |
| Workspace change     | a workspace's `shown` signal (Gnoblin's `Workspace::on_shown`), those there are at start and those that join | `workspace_change_card`, a free popup that takes no input, `dock-clearance` + 16 px up from the bottom of the output |
| First-login card     | once, a second after start; export `window-tools::intro` `show`, `dismiss`, `status`                         | `desk_dialog(..).rows(..)`, 480 px wide                                                                              |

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

## Window motion

The window motion of a minimise, a restore, a maximise and an unmaximise, as the QML shell's session had it and as this session does it.

### What the QML shell's session did

The QML has no window motion of its own. The compositor played it, from the rules of its Lua configuration
(`gnoblin/bingux.lua`, removed from this tree; `git show 0377a69e^:gnoblin/bingux.lua`):

- Open (`:10-21`): 280 ms, ease-out-expo, from the window's centre, scale 0.9 to 1, opacity 0 to 1 by 45 % of the time. Close
  (`:23-31`): 180 ms, ease-out-quad, from the centre, scale 1 to 0.94 and opacity 1 to 0. Neither is in this change.
- The window rule named the animations for the rest (`:114-122`): `minimize = "gnome-minimize"`, `restore = "gnome-restore"`,
  `resize = "gnome-resize"`. They are the compositor's own dock-aware presets (the Lua file's comment, `:7-9`: "Minimize and restore
  keep Gnoblin's dock-aware presets, which travel to and from the dock icon"). Their definitions are in that compositor's
  `src/compositor/animation/gnoblin-animation.c` (`git show 05c99b611^:src/compositor/animation/gnoblin-animation.c` of the Gnoblin
  repository), which is where these numbers come from:
    - **Minimise and restore** (`:392-393` defaults, `:728-785`): 400 ms, ease-out-expo (`ease_progress`, `:841-861`:
      `1 - 2^(-10 t)`, and 1 at the end), pivot at the top left of the window's frame. A minimise moves the frame's top left from its place
      to the dock icon's top left, scales it from 1 to `icon size / frame size` on each axis, and fades it from 1 to 0, all on the one
      curve. A restore is the same run backwards, except that its opacity stays 1: the window comes out of the icon at full opacity.
      The icon is the rectangle the dock published for the window (`setRectangle`, `Dock.qml:2123-2132`, republished 16 ms after any
      layout change, `:359-371`). With none, the window goes to the top left corner of its output (the top right in a right-to-left
      language) at scale 0. A window that fills its output (`meta_window_is_monitor_sized`) does not travel: it fades 1 to 0 (0 to 1 on a
      restore) in place.
    - **Maximise, unmaximise** (and fullscreen and leaving it; `gnome-resize`, `:405-407` defaults, `:2195-2370`): 250 ms,
      ease-out-quad (`1 - (1 - t)^2`), pivot at the top left. The finished window's buffer is drawn scaled and shifted from where the
      old buffer was to where the new one is: translation `(old - new) * (1 - p)` and scale `old / new + (1 - old / new) * p` on each axis,
      `p` the eased progress. The opacity does not change.

### What Gnoblin offers at the pinned revision

- `config.kdl` has `reduced-motion` (`appearance`), `window-fades` and `workspace-slide` switches, and `window-state { maximize-motion }`. The
  window fades are the compositor's own at 200 ms on a curve it fixes (`window-fades` sets `motion.map_fade_ms`,
  `motion.unmap_fade_ms`, `motion.retarget_ms`); they play for a window that maps, closes or is placed elsewhere, **not** for one that
  is minimised or restored (that is a `visible` flag the window state writes, which hides it at once).
- `maximize-motion` (`window_state.maximise_motion`, `policy/glide.rs`): 250 ms on ease-out cubic (`1 - (1 - t)^3`); the window's
  rectangle is written once a frame, so the client draws each size and a frame round the window follows it. A maximise during a
  motion turns it round from where it is. Reduced motion lands it at once. Fullscreen and snapping do not play it. No setting for the
  duration or the curve.
- A plugin can animate any property of any node with a timed write (`Node::set_timed`): the compositor plays `x`, `y`, `scale`, `rotation`,
  `opacity`, `width`, `height` along the progress samples the write carries, so any curve is possible, and `g.motion(ms)` is 0
  under reduced motion. A `view` node draws another node's subtree, **also while it is hidden** (a minimised window's last picture), with
  the window's shadow and rounded corners when `transparent` is true; that is what the window switcher's thumbnails are.
- A window has no minimise target: the foreign-toplevel `set_rectangle` is dropped and the tree has no such property. The dock's
  `dock::tile` export is the target here.

### The route for each

| Motion               | Route                                                                                   | Why                                                                                                                                              |
| -------------------- | --------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------ |
| Minimise, restore    | `window-tools` plugin (`motion.rs`): a ghost of the window, a timed write on its holder | `config.kdl` has nothing for it. A plugin can: the `view` ghost, timed writes with the reference's own curve, the dock's icon from `dock::tile`. |
| Maximise, unmaximise | `config.kdl`: `window-state { maximize-motion true }` in `gnoblin/bingux.kdl`           | The 250 ms is the reference's. The curve (cubic against quad) and fullscreen differ: `config.kdl` has no setting for them. See "Gnoblin gaps".   |

`window-tools` and not `window-frames` owns the minimise and restore motion because the motion belongs to the window and not to its frame: a
window with no server-side frame (a client that draws its own) minimises through the same compositor state, and a minimise comes from the
dock, the window menu, a key, a client and the title bar's button as often as from the frame. `window-tools` already follows what
happens to every window (`minimised`, requests, `unresponsive`) and is always on; the frames plugin draws chrome for the windows that
ask for it.

### How the minimise and restore motion works

`Motion` listens to the windows' `minimised` flag, whoever changed it, and on a change: drops any ghost the window still had; does
nothing under reduced motion (`g.motion` is 0), for a dialog (a window with a parent), or for a window of a workspace that is not showing;
reads the frame (the window's rectangle and the title bar's room, `ClientState::inset`), asks the dock for the icon (`dock::tile`)
and plans (`motion.rs`, `plan`: the table above); builds the ghost, a holder node at the start pose holding a `view` of the window and a
`view` of each of its frame's nodes that hangs above it (the title bar), and writes the holder's `x`, `y`, `scale` and `opacity` as timed
writes over 400 ms on 97 samples of the curve. A restored window is shown at its place by the compositor at once, so it is held clear
(`opacity` 0) until the ghost has landed, and given its opacity back when the ghost is destroyed, which is also when the plugin stops,
so a reload never leaves a window clear. What it gives back is the value the node had before the hold, read first
(`opacity` of the window node), not 1.

**Opacity and window rules** (read at the pinned Gnoblin, `gnoblin-backend` `render/compose.rs`): a window's drawn opacity is the product
`transform.opacity * plugin_opacity * surface_alpha * rule_opacity` (`target`, folding "the plugin's visuals and the client's and rule's
factors", which "live in their own fields"). A rule's `opacity` is `rule_opacity` (`set_window_rule_opacity`), set and reapplied by the
rule while the window matches. The tree's `opacity` property of the window node is the base `transform.opacity`. So a plugin that writes
`opacity` on the window node (this motion, and the title bar's close fade) neither replaces nor erases a rule's opacity: a window with a
rule opacity of 0.9 that is held clear and given its base back is drawn at 0.9 again. `test_a_window_with_a_rule_opacity_comes_back_at_that_opacity`
pins that.

### Gnoblin gaps

See "Gnoblin gaps" in `design/shell.md`: the maximise curve and fullscreen.

## Tests

`tests/desktop/session/test_window_tools.py`: the menu from a title bar right click and its rows, Escape and an outside press,
Maximize and Restore, Hide, Close, Always on Top, `Alt+space`, the move and resize hints, the dialog with Wait, Force Quit and Escape,
the labels (valid, invalid, unknown connector, the hold), the workspace change label (none at start, place and size against the dock's
top, the hold and the fade, a change replacing the card and restarting the hold, a click under the card reaching the window under it and
the keyboard staying with its window), the first-login card (new person, existing person).

`tests/desktop/session/test_window_motion.py` (both renderers): the title bar's minimise button, the dock's tile and the restore key
(`Super+Shift+H`) each with real input while a recorder in the session keeps every frame the compositor presents (`frame_recorder()`,
`docs/desktop-testing.md`). Each frame is held to the 400 ms ease-out-expo curve over the bracket it was presented in (start at the
window's place, part way along the curve, gone at the end; and the restore the other way), the window goes one way once (no frame
where it is missing between two that show it, none where it has turned back: the check for a flicker on a restore), and a frame after
the longest the motion can take shows its end. The title bar's maximise and restore buttons are held to the 250 ms ease-out curve of
`maximize-motion`; reduced motion shows no window part of the way. A motion is made again, each attempt held to all of that, until two
frames fell between 3 and 97 % of the way: on a busy machine the compositor draws a frame every 50 to 100 ms. `motion.rs` holds the
curve, its samples and the plan of each motion as unit tests, which is what pins the curve exactly; the session test shows it
reaches the screen.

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
| Card height                            | 73 (71 and the outline)                   | 70                                            |
| Centre against the output's centre     | 0                                         | 0                                             |
| Bottom edge from the output's bottom   | 119 (120 and the outline)                 | 120                                           |
| "Workspace N" left inset, top offset   | 17, 20                                    | 16, 19                                        |
| Name left inset, top offset            | 17, 40                                    | 17, 38                                        |
| Fill, flat                             | (44, 44, 44)                              | (44, 44, 44)                                  |
| Fill, glass (over the wallpaper/black) | (42, 51, 55) over the reference wallpaper | (38, 38, 38) over black                       |

Differences left: the card is 1 px shorter than the QML's, because the QML's `Text` items are whole pixel heights (15 and 20 for 12 and
16 px text) where the desktop text styles' 1.21 leading gives 14.5 and 19.4. The glass fill differs only in what is behind it.
Not captured: 2x. The session's `output apply scale=2` leaves the capture unchanged and the script's capture sees no card, so the 2x
pairs are not made; the component's own embed tests cover 1x and 2x in both schemes. The pairs are in
`~/.cache/bingux-shell-port/parity/workspace-change/` (reference) and the box's `~/parity-wc/` (plugin).

## Status

Written; see the session test results in the commit that added them. Not done: removing the QML (`WorkspaceChange*.qml`, `WorkspaceState.qml` and `tests/workspace-change.py` stay until the shell is cut over), the 12 px margin the
QML's panel window gave a dialog.
