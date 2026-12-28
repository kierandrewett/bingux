# Bingux window frames

A program that draws no titlebar of its own (a terminal, a Qt program, any client that honours server-side decorations) gets
one from the compositor. On the Bingux desktop that titlebar is drawn by the `bingux-window-frames` plugin with bingux-ui, and it
is bingux-ui's own header bar: the one a bingux-ui window with only a title and the window buttons draws for itself, live, so
its height, title type, window buttons, spacing, hover and pressed states are that header bar's, in the same colour scheme.

A window that draws its own frame is left alone, GTK programs and bingux-ui programs among them: they ask for no server-side
decoration. An X11 program says the same with its Motif hints (GTK and Qt set them when a window has its own header bar), and the
compositor reads them, also when the program changes them after the window opened. A window whose rule says `decoration "none"`
keeps no frame either (the window has the tag `frameless`).

## Dialogs

A modal dialog (a file manager's Properties window, a save-changes question) is part of the window it belongs to, not a second
window:

- It opens centred on its parent's frame, and stays on the parent's screen.
- It moves and resizes with the parent, and stays centred.
- It has no frame of its own: the parent's is the only one.
- The parent is dimmed while the dialog is up, and comes back to full brightness when the dialog closes. A click on the dimmed parent
  brings the dialog forward.

A dialog that is not modal is an ordinary window with its own frame.

## What a frame is

| Part               | What it does                                                                                                                                                            |
| ------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| The bar            | 32 logical pixels tall (the slim header bar) with a 1 px hairline under it: the room the window's layout leaves above its content (33 px). Its fill is the chrome tone. |
| The title          | One line in the header's title type, centred on the bar, cut with an ellipsis where it would run under the buttons.                                                     |
| Minimise, maximise | 24 px circles, 32 px to press. The pointer over one shows the hover layer; a button held down shows the pressed layer. Maximise is restore on a maximised window.       |
| Close              | The same circle; it lights red under the pointer and darker while held. It fades the window out over 180 ms and asks it to close.                                       |
| The handles        | Eight, round the window. They reach 20 px outside it (`resize-reach`) and give way to any window beside them.                                                           |

A window that does not have the keyboard is drawn with its title and glyphs dimmed, as any bingux-ui window's header is. A maximised, tiled or fullscreen
window has no handles, and a fullscreen window has no bar.

What the pointer does on a frame:

| Gesture                            | Result                                                                                                               |
| ---------------------------------- | -------------------------------------------------------------------------------------------------------------------- |
| Press on the bar or a button       | The window takes the keyboard and comes to the top (unless `raise-on-click` is off in `focus`).                      |
| Press and move 4 px on the bar     | Moves the window; a maximised or snapped window floats again first, and a drop on a screen edge tiles it.            |
| Double click on the bar            | What `action-double-click-titlebar` says (maximise or restore by default).                                           |
| Middle click on the bar            | What `action-middle-click-titlebar` says (lower by default).                                                         |
| Right click on the bar             | What `action-right-click-titlebar` says (the window menu by default).                                                |
| Click on minimise, maximise, close | Minimises, maximises or restores, closes. A close that the program refuses (it asks to save) brings the window back. |
| Press on a handle and move         | Resizes the window from that side or corner.                                                                         |

The three `action-*-titlebar` keys are in the `window-state` block of `config.kdl` (see Gnoblin's window management guide).

## Turn it on

The session's `config.kdl` turns Gnoblin's own frames off and loads this plugin:

```kdl
window-frames false
bingux-window-frames {
    path "/usr/lib/bingux/plugins/libbingux_shell_window_frames.so"
    resize-reach 20     // logical pixels outside each edge and corner that start a resize, 1 to 64
}
```

`resize-reach` may also be written as a property (`bingux-window-frames resize-reach=12`). A value outside 1 to 64 is reported
with its line and keeps the default. Saving the file moves the handles of every open window at once.

Leave Gnoblin's own `window-frames` on and both plugins draw a titlebar on the same window. To go back to Gnoblin's,
remove the `bingux-window-frames` block and the `window-frames false` line.

## Colours

The frame follows the desktop's colour scheme and accent live, exactly as a bingux-ui window does: light in the light scheme,
dark in the dark one. The accent does not show in a titlebar (a header bar has no accent in it). A change in the settings
draws the frame again within a moment, with no restart.

## Troubleshooting

`gnoblinctl plugin call window-frames::status` answers one JSON text. Under `frames` it has, for every framed window, where its bar
and eight handles are (as the compositor holds them), the height of the bar's chrome, and the three buttons as the bar's layout has
them with the label each has for a screen reader (`Minimize`, `Maximize` or `Restore`, `Close`). Under `windows` it has a row for every
window: its `decoration` and `kind`, whether it is an X11 window (`xwayland`), its parent, and whether the plugin framed it, attached it to a parent, or dimmed it.

`gnoblinctl plugin call window-frames::history` answers one JSON text with, under `frames`, a row for every framed window and the
states the plugin saw it in, oldest first (up to 256): its `width` and `height`, whether it is `maximised` or `minimised`, and when
it was first seen in that state (`at`, milliseconds since the Unix epoch). A maximise with motion shows the widths it grew through,
and a minimise with motion shows the state ending a motion's length after the press.

| Symptom                       | Look at                                                                                                                                                                          |
| ----------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| A window has no titlebar      | `gnoblinctl window list`: `decoration` is `server` for a window the plugin frames, `client` or `none` for others.                                                                |
| Two titlebars                 | Gnoblin's own `window-frames` is on: `window-frames false` in `config.kdl`.                                                                                                      |
| A dialog is a separate window | `status`, `windows`: the dialog's `kind` is `modal` and its `parent` is set when it is attached. A dialog that is not modal, or has no parent, is placed by the compositor once. |
| `shell: slow turn` in the log | The plugin spent more than 5 ms of CPU in one callback. `BINGUX_SHELL_TIMING=1` logs every turn.                                                                                 |

## How it is drawn

The plugin makes one bingux-ui root for each framed window, as wide as the window: `HeaderBar::new(title).slim(true)` with
`WindowControls` in a `Screen`, the components and builder calls an application uses for a window that holds a title and the window
buttons. Hover, press and the dim of a window without the keyboard are those components' own. The root asks for what a click on the
bar means (move, double, middle and right click, the three buttons) and the plugin does it with the window settings above. The
height of the bar is not a number in the plugin: it is where the root's layout put the window's content, and the same token
(`Dim::TitleBar`) gives every bar its height. The facts and the timing are in `design/surfaces/window-frames.md`.
