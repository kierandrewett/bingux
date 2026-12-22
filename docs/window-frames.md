# Bingux window frames

A program that draws no titlebar of its own (a terminal, a Qt program, any client that honours server-side decorations) gets
one from the compositor. On the Bingux desktop that titlebar is drawn by the `bingux-window-frames` plugin with bingux-ui, so
it looks like the titlebar of a bingux-ui window: the same height, title type, window buttons, spacing, hover and pressed
states, in the same colour scheme.

A window that draws its own frame is left alone, GTK programs and bingux-ui programs among them: they ask for no server-side
decoration. A window whose rule says `decoration "none"` keeps no frame either (the window has the tag `frameless`).

## What a frame is

| Part               | What it does                                                                                                                                                      |
| ------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| The bar            | 48 logical pixels tall with a 1 px hairline under it: the room the window's layout leaves above its content (49 px). Its fill is the chrome tone.                 |
| The title          | One line in the header's title type, centred on the bar, cut with an ellipsis where it would run under the buttons.                                               |
| Minimise, maximise | 24 px circles, 32 px to press. The pointer over one shows the hover layer; a button held down shows the pressed layer. Maximise is restore on a maximised window. |
| Close              | The same circle; it lights red under the pointer and darker while held. It fades the window out over 180 ms and asks it to close.                                 |
| The handles        | Eight, round the window. They reach 20 px outside it (`resize-reach`) and give way to any window beside them.                                                     |

A window that does not have the keyboard is drawn with its title and glyphs in the muted ink. A maximised, tiled or fullscreen
window has no handles, and a fullscreen window has no bar.

What the pointer does on a frame:

| Gesture                            | Result                                                                                                               |
| ---------------------------------- | -------------------------------------------------------------------------------------------------------------------- |
| Press on the bar                   | The window takes the keyboard and comes to the top (unless `raise-on-click` is off in `focus`).                      |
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

`gnoblinctl plugin call window-frames::status` answers one JSON text: for every framed window, where its bar, title, three
buttons and eight handles are (as the compositor holds them), the button labels (`window-minimize-symbolic`,
`window-maximize-symbolic` or `window-restore-symbolic`, `window-close-symbolic`) and the tags `hover` and `pressed`, and how
many pictures the plugin drew and reused.

| Symptom                       | Look at                                                                                                           |
| ----------------------------- | ----------------------------------------------------------------------------------------------------------------- |
| A window has no titlebar      | `gnoblinctl window list`: `decoration` is `server` for a window the plugin frames, `client` or `none` for others. |
| Two titlebars                 | Gnoblin's own `window-frames` is on: `window-frames false` in `config.kdl`.                                       |
| `shell: slow turn` in the log | The plugin spent more than 5 ms of CPU in one callback. `BINGUX_SHELL_TIMING=1` logs every turn that drew.        |

## How it is drawn

The plugin draws nothing itself. Each part (the fill, a title, a button in one state) is a `bingux_ui::shell::FramePart`,
drawn once by one bingux-ui root for its look and kept, and every window that shows the same part shares the one picture. The
bar's fill is one pixel wide and the compositor stretches it over the bar. A resize writes the places of the nodes and draws
nothing; a title wider than its room is drawn once for each width it shows. The facts and the timing are in
`design/surfaces/window-frames.md`.
