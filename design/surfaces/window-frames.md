# Window frames

The titlebar and the resize handles of every window the compositor frames, as a native Gnoblin plugin drawn with bingux-ui.
Plugin: `shell/plugins/window-frames` (`bingux-window-frames`). The titlebar is bingux-ui's own header bar, live, in a bingux-ui
root for each window: `HeaderBar::new(title).slim(true)` with `WindowControls`, in a `Screen`, as an application mounts them for a
window that holds only a title and the window buttons (`crates/ui/src/shell/window.rs`, `screen.rs`). Use and settings:
`docs/window-frames.md`.

Gnoblin bundles a `window-frames` plugin that draws a 28 px titlebar and the handles with iced. Bingux replaces it: a window framed
by the compositor (a terminal, a Qt program, anything that honours server-side decorations) gets the titlebar a bingux-ui window draws
for itself, not a picture of one. There is no QML reference: the shell never drew frames. The behaviour is Gnoblin's plugin's, the
look and the pointer states are `HeaderBar`'s and `WindowControl`'s.

Gnoblin no longer has the protocol the old GTK helper served: `gnoblin_window_frame_v1` was deleted and the `frame-renderers` setting
is refused (`crates/gnoblin-wayland/tests/protocols.rs`, `the_deleted_window_frame_global_is_not_advertised`;
`crates/gnoblin-config/tests/validation.rs:226`). `helpers/frame`, its Makefile and installer lines, the `bingux-frame` launcher, its
packaging entries and the `frame-renderers` and `frame` settings of `gnoblin/bingux.lua` are removed with this plugin.

## Behaviour

What the plugin does, from Gnoblin's `plugins/window-frames/src` (`lib.rs` unless a file is named), and where it is here
(`shell/plugins/window-frames/src`).

| Behaviour                                                                                                                                                                                                                 | Gnoblin                                                                          | Here                                                                                                                             |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------- |
| A frame for every window whose `decoration` is `server`, none for one whose node has the tag `frameless`; a window that stops matching loses its frame                                                                    | `sync` 446-464, 134-140                                                          | `frame.rs` `sync`, `frameless`                                                                                                   |
| The seat is told a plugin draws decorations while a generation runs; a reload starts the new generation before the old retires (marker node)                                                                              | `main` 291-353, `retire` 410-430                                                 | `lib.rs` `install`, `retire`                                                                                                     |
| The bar's room is what the layout leaves above the content (`ClientState.inset`): where the root's `Screen` put its content; fullscreen has none                                                                          | `write_inset` 561-583                                                            | `frame.rs` `write_inset`, `bar.rs` `Bar::chrome`, `model.rs` `update`                                                            |
| A press of any button takes the window: focus, and raise unless `raise_on_click` is off                                                                                                                                   | `take_press` 833-846                                                             | `input.rs` `take_press`, for every press the root is sent                                                                        |
| A left press on the bar held and moved 4 px is the std move drag from where it went down; a maximised or snapped window floats first; the release ends it                                                                 | `bar_motion` 848-881, `bar_release` 883-897                                      | the root asks `DragMove`; `gesture.rs` `Bar`; `input.rs` `bar_motion`, `bar_release`                                             |
| Two left presses within 400 ms and 4 px are a double click; a press that became a move is not the first of one                                                                                                            | `on_bar` 782-824, `DOUBLE_CLICK` 61                                              | `HeaderBar` (`TITLEBAR_DOUBLE_CLICK`): the root asks `Titlebar { Double }`; an application window maximises on it too            |
| A double, middle or right click does what `WindowState.titlebar_double_click`, `titlebar_middle_click` and `titlebar_right_click` say                                                                                     | `on_bar`, `run_action` 899-925                                                   | `input.rs` `on_request`, `run_action`                                                                                            |
| Minimise, maximise (restore on a maximised window), close                                                                                                                                                                 | `Button` 143-172, `on_button` 927-959                                            | `WindowControls`' own buttons ask `Minimize`, `ToggleMaximize`, `Close`; the glyph is Restore while `Bar::set_maximised` says so |
| Close fades the window out over 180 ms to 0.92 of its size, then asks it to close, and fades it back in over 120 ms if it is still there 1.5 s later                                                                      | `close` 1006-1049, 55-59                                                         | `input.rs` `close`, `gesture.rs` `Closing`                                                                                       |
| Eight handles, reaching `resize-reach` (20 px) outside the window, over windows behind it and under windows in front of it, each showing its resize cursor                                                                | `ResizeHandle` 175-228, `build` 466-539                                          | `model.rs` `Handle`, `frame.rs` `build`, `input.rs` `on_handle`                                                                  |
| No handles on a maximised, tiled or fullscreen window                                                                                                                                                                     | `write_places` 668-693                                                           | `model.rs`                                                                                                                       |
| `resize-reach` (1 to 64) in the plugin's block, read at start and on a saved change; a mistake is reported with its line and keeps the default                                                                            | `config.rs`, `reconfigure` 355-374                                               | `config.rs`, `lib.rs` `reconfigure`                                                                                              |
| A window with `kind` `modal` and a live `parent_window` is attached to its parent: centred on the parent's frame, kept inside its output, following the parent's `x`, `y`, `width` and `height`, with no frame of its own | not in Gnoblin's plugin (std `place_dialog` centres a dialog once, when it maps) | `attach.rs` `track`, `place`, `follow`; `frame.rs` `sync` leaves the dialog unframed                                             |
| The parent of an attached dialog is dimmed to 0.7 of its brightness (a black picture at 30%) in over 0.5 s and out over 0.25 s; a press on it gives the keyboard to the dialog                                            | not in Gnoblin's plugin                                                          | `attach.rs` `acquire`, `release`, `Dim`                                                                                          |
| The `appearance` accent is the hover fill of a button, and its corner radius the button's                                                                                                                                 | `Look::of` 80-105                                                                | Not carried over: see "Look"                                                                                                     |

Differences from Gnoblin's plugin, each with its reason:

- Attaching a modal dialog to its parent and dimming the parent are new here: a dialog opens over its parent as one piece, as a
  modal dialog of a GNOME application does, instead of as a second window the person must find. The numbers (centred on the parent's
  frame, brightness 0.7, 0.5 s in and 0.25 s out) are GNOME Shell's, minus its easing: the dim eases linearly.

- A button acts on a release only if its press began on it, as a header bar's button does; Gnoblin's acted on any release over it.
- A button shows a held-down state that Gnoblin's did not draw; a header's button has one.
- A press on a window button also takes the window (keyboard, raise), as a press on the rest of the bar does; Gnoblin's buttons did not.
- The handles do not give way to other windows (Gnoblin's set `yield_to_windows`): a window's handles take the pointer over the
  windows behind it, as its own edges would, and a window in front covers them.
- The bar is 33 px (the slim header, `Dim::TitleBar` 32 px, and its hairline), not 28, because that is the header's own height; the
  plugin states no number, it reads the height from the layout of the root.
- The accent and corner radius of Gnoblin's `appearance` object do not reach the bar. A bingux-ui header has no accent in it and its
  buttons are circles whatever the radius. Colour scheme and accent are read as every bingux-ui window reads them
  (`bingux_shell_host::follow`: the portal, `bingux.toml`, `gsettings`, `BINGUX_*` pins).

## Windows that draw their own frame, and modal dialogs

Who gets a frame is the compositor's answer, published as the window's `decoration`; the plugin frames only `server` windows.

| Window                                                                                                 | `decoration` | Frame |
| ------------------------------------------------------------------------------------------------------ | ------------ | ----- |
| Wayland, asked for server-side (`xdg-decoration`, or KDE's protocol: foot, Qt, GTK with no header bar) | `server`     | yes   |
| Wayland, draws its own (GTK 4 and libadwaita with a header bar, GTK 3)                                 | `client`     | no    |
| X11 with no `_MOTIF_WM_HINTS`, or hints that ask for decorations                                       | `server`     | yes   |
| X11 whose `_MOTIF_WM_HINTS` ask for none (GTK and Qt set this on a window with its own header bar)     | `client`     | no    |

The X11 row needs the compositor to read the hints, and to follow a client that changes them after it mapped (Gnoblin pull request
"an X11 window that asks for no decorations is not framed"). Without it every X11 window is `server` and a GTK or Qt header bar is
framed a second time.

A modal dialog is part of its parent, not a window of its own:

- It is a window with `kind` `modal` and a `parent_window`. A Wayland client says so with `xdg_toplevel.set_parent` and
  `xdg_dialog_v1.set_modal`; an X11 client with `WM_TRANSIENT_FOR` and `_NET_WM_STATE_MODAL` (set before it maps, or asked for
  later with a client message, which the compositor follows). A dialog that is transient but not modal is an ordinary window
  with its own frame, placed by the compositor once.
- `attach.rs` centres it on the parent's frame (the content and the bar above it), clamps it to the parent's output, and does so
  again whenever the parent's `x`, `y`, `width` or `height` changes, so the dialog moves and resizes with it. A dialog whose parent
  closes lets go, and the plugin stops placing it.
- Its own frame is skipped (`sync` treats a window with an attached parent as not framed), so the parent's frame is the only one.
- The parent gets a child `buffer` node named `attached-dim`: one black pixel stretched over the parent's frame, `input_mode`
  `capture`, opacity animated to 0.3 over 0.5 s (0.7 of the brightness) and back to 0 over 0.25 s, after which the node is
  destroyed. Two dialogs on one parent share the dim; it goes with the last. A left press on it focuses the newest dialog, as a
  window with a modal dialog hands the keyboard to the dialog.

The dim node is not the parent's frame: the bar, the handles and the window's own picture are unchanged under it.

## Look

The frame is the header bar of a bingux-ui window: the plugin mounts `Screen::new(HeaderBar::new(title).slim(true).trailing(WindowControls))`
(`bar.rs`), the same components and builder calls an application uses, in a bingux-ui embed root as wide as the window. It restates
none of the numbers below; each is the component's own.

| Part                  | Where it comes from                                                                                                                                        |
| --------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Bar height            | `Dim::TitleBar` (32 px at regular density, 44 px at compact; `HeaderBar::slim`); an app header that holds other controls stays `Dim::Header` (48 px)       |
| Fill                  | `Paint::Sidebar`, the chrome tone (`screen.rs`): dark `#2e2e32`, light `#ebebed`                                                                           |
| Hairline              | `Dim::Hairline` 1 px, `Paint::Separator` over `Paint::Bg`, where the screen's content column meets the header; it is in the frame                          |
| Room above the window | the bar and its hairline: 33 px, read from the laid-out root (`Bar::chrome`) and written to `ClientState.inset`                                            |
| Title                 | `EMPHASIS`, centred on the bar, clear of the buttons, from the start when it cannot be centred, one line with an ellipsis (`HeaderBar` lays it out itself) |
| Window buttons        | `WindowControls`: three 24 px circles (`Dim::WindowControl`), 4 px apart, the last 8 px from the edge, 16 px glyphs, 32 px targets, centred on the bar     |
| Hover, press, focus   | `WindowControl`'s own: the hover and press layers, danger red for close                                                                                    |
| Not the active window | `HeaderBar` and `WindowControl` dim the title and the glyphs (`Ink::Muted`, `Paint::Muted`); the host says so (`EmbedRoot::set_window_active`)             |
| Maximised             | the maximise button shows Restore (`EmbedRoot::set_maximized`)                                                                                             |
| Schemes, scales       | the desktop's scheme and accent, live (`follow`), at the node's `buffer_scale`: the root is resized when it changes                                        |

## Node layout

```
window                                  (the client's content, at the window's x y)
├─ buffer "titlebar"   placement=frame   x 0, y -33, width W, height 33; label = the window's title
│                       painted by the bingux-ui root of the bar: the shell host's `Handle::mount`
├─ node "resize-handle" ×8               input_mode=capture; stacked with the window, so over the windows behind it; places by Handle::rect
└─ buffer "attached-dim"                  only while a modal dialog is attached to this window: 1x1 black, over the frame, opacity 0.3
```

The bar's node is a mounted content of `bingux-shell-host` (`MountSpec`): the host makes the `buffer` node under the window, sizes it,
follows its `buffer_scale`, maps the compositor's pointer events to the root, and paints the root when it asks for a frame, writing
only a frame that has damage. `bar.rs` is what the plugin keeps: `BarContent` is the content the host paints (it applies the window's
facts and collects the tree's `WindowRequest`s after each tick), `Bar` the plugin's side.

The plugin also keeps a node named `window-frames-generation` under the root while a generation runs, and sets `decorations_available`
on the seat. `gnoblinctl plugin call window-frames::status` reads the nodes back and the layout of each root: where the three buttons
are and what each is labelled.

The status is a JSON object with three keys:

| Key       | What it holds                                                                                                                                                                                                                                                                                                                       |
| --------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `frames`  | One row for each framed window: the bar and the eight handles as the compositor holds them, the chrome height, and the buttons with their labels                                                                                                                                                                                    |
| `windows` | One row for every window the compositor has, framed or not: `app_id`, `title`, `decoration`, `decoration_wanted`, `kind`, `parent` (the parent's `app_id`), `xwayland` (an X11 client's window), `framed`, `attached` (this plugin placed it on its parent), `dimmed` (a dialog is attached to it), and `x`, `y`, `width`, `height` |
| `cursor`  | The seat's current cursor shape                                                                                                                                                                                                                                                                                                     |

A test reads `windows` to see which windows got a frame and why the others did not (`decoration` `client`, or `attached`).

`window-frames::history` is the other read-back, for a motion: the states each framed window went through, oldest first (the last 256),
each with its `width`, `height`, `maximised`, `minimised` and the time the plugin first saw it (`at`, milliseconds since the Unix epoch).
The plugin notes a state whenever a property it follows changes and the state differs from the last one. A session test reads a motion
from it once the motion has ended: a poll of `status` sees the states it lands on, which a busy machine decides.

### What the root asks of the window

| The root asks (`WindowRequest`)            | The plugin does                                                                                    |
| ------------------------------------------ | -------------------------------------------------------------------------------------------------- |
| `DragMove` (a press on the bar's own area) | arms the gesture: the left press held and moved 4 px is `begin_frame_move`, the release `end_drag` |
| `Titlebar { Double }`                      | the std `titlebar_double_click` action                                                             |
| `Titlebar { Middle }`, `{ Right }`         | `titlebar_middle_click`, `titlebar_right_click`                                                    |
| `Minimize`, `ToggleMaximize`               | std `minimise`, `maximise` or `unmaximise`                                                         |
| `Close`                                    | the close fade, then the close, and the fade back if the window is still there 1.5 s later         |

The compositor's pointer events reach a `Sink` before the root hears them (`take_press`: focus and raise on every press; where the
press was; the motion and release of the gesture).

## Performance

The frames are drawn on the compositor's one plugin thread, shared with every other plugin, whose budget is 5 ms of CPU a turn
(`design/shell.md`, "Native plugins"). Each window has a bingux-ui root of its own, so the cost is the root's:

- The host prepares the process's font caches and text engine in turns of its own while the plugin is idle (`bingux_shell_host::start`;
  an idle plugin is woken every 50 ms until it is done), so the first root made finds them unless it is made before the warm-up ends
  (below). Before that retry a frame plugin had no turn before its first window, and the first root built the text engine inside the `sync` callback: 34 ms of CPU, seven times the budget.
- The plugin builds a window's root in the callback that sees the window (`sync`), lays it out once to read the chrome's height, and
  mounts it. The host paints the root's first frame in a turn of its own and leaves a pane that used the turn's 3 ms slice to the next
  turn, so a first root costs two turns and not one of the sum.
- A root made while the font warm-up still runs (a window that opens in the first moments of the plugin, on a busy machine: the warm-up
  took 1.4 s with the load at three times the cores) builds nothing until the text engine is handed over, so it has no layout to read
  and the bar's chrome is 0. The bar reads it in the host's first tick after the root builds and tells its sink (`Sink::laid_out`),
  which places the frame again: the bar's node takes its height and its top (the chrome above the window's content: `FrameModel`
  writes the bar's `y` whenever the chrome changes, not once when the node is made), the handles move and the window gets its room
  (`ClientState.inset`). Until then the window has no bar and no room for one. A bar whose top was fixed when the node was made would
  stay over the top of the window's content when the chrome came late, and a press above the content would reach nothing.
- A bar at rest paints nothing and asks for no frame; a resize or a scale change repaints that bar only, and the host writes the
  picture once with its damage. A window that did not change is not touched.
- Each outermost callback of the plugin is timed on the thread's CPU time (`turns.rs`); one over 5 ms logs `shell: slow turn`. The
  paints are the host's turns, which log `shell: slow turn` and `shell: slow write` the same way. `BINGUX_SHELL_TIMING=1` logs every
  turn.

### Measured

`tests/desktop/perf-window-frames.py OUT.md` writes the table for 1, 5 and 20 windows at output scale 1 and 2: root build, first frame,
one resize step and a refocus (CPU time of the plugin thread in microseconds, median and largest), and the compositor's memory for each
root. Release build, software renderer (the plugin thread's work is the same on both), a headless session on a shared build machine
with a load average of 17 to 25 while it ran, so every figure is an upper bound and `BINGUX_BUDGET_GATE=1` was not used:

| Scale | Windows | Root build   | First frame | Resize step | Refocus     | Memory for each root | Slow turns |
| ----- | ------- | ------------ | ----------- | ----------- | ----------- | -------------------- | ---------- |
| 1x    | 1       | 3605 / 3605  | 1153 / 1153 | 585 / 955   | 25 / 25     | 5.4 MB               | 0          |
| 1x    | 5       | 2127 / 3733  | 1505 / 1672 | 567 / 1981  | 1098 / 1128 | 2.4 MB               | 0          |
| 1x    | 20      | 2373 / 13346 | 1806 / 2429 | 575 / 1636  | 1323 / 3251 | 1.8 MB               | 4          |
| 2x    | 1       | 3612 / 3612  | 922 / 922   | 630 / 1591  | 25 / 25     | 10.0 MB              | 0          |
| 2x    | 5       | 1936 / 3269  | 1945 / 2109 | 633 / 1008  | 1314 / 1879 | 5.9 MB               | 0          |
| 2x    | 20      | 2014 / 3546  | 2000 / 3399 | 631 / 887   | 1312 / 2138 | 5.0 MB               | 0          |

Every median is under the 5 ms budget, and so is every largest figure except the root build of one of the twenty windows at 1x (13.3 ms,
four slow turns in that run). The run of twenty windows at 2x has no slow turn. The machine was loaded and the run was not repeated,
so that figure may be the machine's and not the plugin's. The memory column divides the growth of the compositor's resident set by the
number of windows: the first root carries the text engine and the font caches the others share, so the figure falls with the count. A
refocus repaints two bars (one dims, one lights); with one window the click changes nothing, which is why it costs 25 µs.

An earlier run, before the host prepared the text engine while idle, measured the first root of every session at 34 ms of CPU in the
`sync` callback (a `shell: slow turn`). The script's table missed it: the script read the `window-frames-turn` lines, and the plugin
logs a slow turn as a warning instead. The script reads both now.

### Parity

`tests/desktop/parity-window-frames.py OUT_DIR` puts the bar of the `title_only` example (a bingux-ui window whose header is
`HeaderBar::new(title).slim(true)` with `WindowControls`, 760 px wide: below `NARROW_BELOW`, 740 px, a window is a phone's and draws the
44 px compact bar, where a frame is always the desktop's 32 px one) over the frame of a terminal at the same width, in both schemes at
1x and 2x, on both renderers (the numbers are the same on both), and measures the largest difference of any channel, 0 to 255, over
the bar's fill, the title, the three buttons and the whole bar:

| State                                  | Fill max | Title max         | Buttons max              | Whole bar max            |
| -------------------------------------- | -------- | ----------------- | ------------------------ | ------------------------ |
| At rest (both schemes, 1x and 2x)      | 1        | 1                 | 1                        | 1                        |
| The pointer over maximise              | 1        | 1                 | 2                        | 2                        |
| The pointer over close, and held on it | 1        | 1                 | 26 at 1x, 36 to 37 at 2x | 26 at 1x, 36 to 37 at 2x |
| The terminal without the keyboard      | 1        | 17 dark, 41 light | 16 dark, 41 light        | 17 dark, 41 light        |

What differs, and why:

- Over close the interior of the red circle matches. The 70 pixels at 1x and 170 at 2x that differ lie on the circle's anti-aliased
  edge, by up to 26 levels (36 at 2x). A glyph's edge matches to 1 level at rest, and nothing here shows why the circle's edge differs.
  [INFERENCE] The program draws through its own window surface and the frame through a raster surface of the embed host, and the two
  may anti-alias a filled rounded rectangle differently.
- The last row compares the program's bar, which has the keyboard, with the frame of the terminal, which does not: the title and the
  glyphs are dimmer in the frame, as `HeaderBar` draws a window that is not the active one. The size of the difference is the dim.

## Tests

| Test                                                 | What it holds                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| ---------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `crates/ui/src/shell/window_chrome_tests.rs`         | In an embed root: the title and glyphs dim when the host says the window is not active, in both schemes at 1x and 2x, and nothing else does; Restore while maximised; the slim bar is `Dim::TitleBar` tall, a full header 48 px; the requests each press asks for                                                                                                                                                                                               |
| `crates/ui/src/style/tokens.rs`                      | The title bar token holds a window button's target at every density and is 32 px at regular density                                                                                                                                                                                                                                                                                                                                                             |
| `shell/host/tests/contract.rs` (mounted contents)    | The shell host mounts a content under a node it does not own, paints it, follows its scale, resizes it, and lets it go with its parent                                                                                                                                                                                                                                                                                                                          |
| `shell/plugins/window-frames/tests/contract.rs`      | The model's writes and the handles' rectangles; the bar against an application's title-only header to the pixel in both schemes at 1x and 2x, active and not; the requests a click asks the sink for; nothing painted at rest                                                                                                                                                                                                                                   |
| `shell/plugins/window-frames/src/{gesture,turns}.rs` | Gestures and turn budget logging                                                                                                                                                                                                                                                                                                                                                                                                                                |
| `tests/desktop/session/test_window_frames.py`        | Session with real pointer input on both renderers: drag, double, middle and right click, each button, each handle, `frameless`, title, focus, accent, scheme (also a config and gsettings that disagree), refused close, reach, scale 2, titles that fit are not cut, 20 windows                                                                                                                                                                                |
| `tests/desktop/session/test_window_state.py`         | Session on both renderers: with motion a maximise grows through widths between its sizes and ends on the work area, and a minimise is noted no sooner than the motion lasts; under `reduced-motion` a maximise is one step and a minimise does not wait for the motion; a restore (`Super+Shift+H`) brings the window back where it was, whole. Read from `window-frames::history` once the motion has ended                                                    |
| `tests/desktop/session/test_app_windows.py`          | GTK 4 and libadwaita clients and the real Nautilus, Wayland and X11, both renderers: a window with its own header bar stays bare and one with none is framed; a modal dialog is centred on its parent (kept on screen), unframed, follows the parent's move, dims the parent to 0.7 and lets it go; Nautilus's Properties window, opened by a right click on a folder, is attached to it on both backends; a transient dialog that is not modal keeps its frame |
| `tests/desktop/session/test_cursor_scale.py`         | The pointer's picture, measured with grim's `-c` against a capture without it: a shell surface's, foot's, GTK 4's (Wayland) and an X11 client's are as large at scale 2 as at scale 1                                                                                                                                                                                                                                                                           |
| `tests/desktop/parity-window-frames.py`              | The `title_only` example's bar over a terminal's frame in both schemes at 1x and 2x, with numbers                                                                                                                                                                                                                                                                                                                                                               |
| `tests/desktop/perf-window-frames.py`                | The performance table                                                                                                                                                                                                                                                                                                                                                                                                                                           |

## Gaps in Gnoblin

- The seat property `decorations_available` is in Gnoblin's schema (`crates/gnoblin-schema/schema/tree/seat.toml`), but the marker node
  named `window-frames-generation` is not documented anywhere (not in the docs, the schema or the window-frame recipe): it is a private
  detail of Gnoblin's bundled plugin. This plugin depends on it so that a reload between the two frame plugins does not take the seat's
  declaration away. It needs a documented way for a plugin to say "I draw the decorations" (a counted claim on the seat, say). Filed as Gnoblin issue #895.
- No in-process test double for `Host`: a plugin that uses `Host` directly can be tested only in a session, so this plugin keeps its
  decisions (`model`, `gesture`, `bar`) free of the tree and tests them without a compositor.
- `Node::set_pixels` copies the whole picture whatever its damage (`design/shell.md`); a bar's write is the whole bar.
