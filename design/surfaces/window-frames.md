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

| Behaviour                                                                                                                                                  | Gnoblin                                  | Here                                                                                                  |
| ---------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------- | ----------------------------------------------------------------------------------------------------- |
| A frame for every window whose `decoration` is `server`, none for one whose node has the tag `frameless`; a window that stops matching loses its frame     | `sync` 446-464, 134-140                  | `frame.rs` `sync`, `frameless`                                                                        |
| The seat is told a plugin draws decorations while a generation runs; a reload starts the new generation before the old retires (marker node)             | `main` 291-353, `retire` 410-430         | `lib.rs` `install`, `retire`                                                                          |
| The bar's room is what the layout leaves above the content (`ClientState.inset`): where the root's `Screen` put its content; fullscreen has none          | `write_inset` 561-583                    | `frame.rs` `write_inset`, `bar.rs` `Bar::chrome`, `model.rs` `update`                                 |
| A press of any button takes the window: focus, and raise unless `raise_on_click` is off                                                                    | `take_press` 833-846                     | `input.rs` `take_press`, for every press the root is sent                                             |
| A left press on the bar held and moved 4 px is the std move drag from where it went down; a maximised or snapped window floats first; the release ends it | `bar_motion` 848-881, `bar_release` 883-897 | the root asks `DragMove`; `gesture.rs` `Bar`; `input.rs` `bar_motion`, `bar_release`               |
| Two left presses within 400 ms and 4 px are a double click; a press that became a move is not the first of one                                             | `on_bar` 782-824, `DOUBLE_CLICK` 61      | `HeaderBar` (`TITLEBAR_DOUBLE_CLICK`): the root asks `Titlebar { Double }`; an application window maximises on it too |
| A double, middle or right click does what `WindowState.titlebar_double_click`, `titlebar_middle_click` and `titlebar_right_click` say                      | `on_bar`, `run_action` 899-925           | `input.rs` `on_request`, `run_action`                                                                 |
| Minimise, maximise (restore on a maximised window), close                                                                                                  | `Button` 143-172, `on_button` 927-959    | `WindowControls`' own buttons ask `Minimize`, `ToggleMaximize`, `Close`; the glyph is Restore while `Bar::set_maximised` says so |
| Close fades the window out over 180 ms to 0.92 of its size, then asks it to close, and fades it back in over 120 ms if it is still there 1.5 s later       | `close` 1006-1049, 55-59                 | `input.rs` `close`, `gesture.rs` `Closing`                                                            |
| Eight handles, reaching `resize-reach` (20 px) outside the window, giving way to windows (`yield_to_windows`), each showing its resize cursor             | `ResizeHandle` 175-228, `build` 466-539  | `model.rs` `Handle`, `frame.rs` `build`, `input.rs` `on_handle`                                       |
| No handles on a maximised, tiled or fullscreen window                                                                                                      | `write_places` 668-693                   | `model.rs`                                                                                            |
| `resize-reach` (1 to 64) in the plugin's block, read at start and on a saved change; a mistake is reported with its line and keeps the default             | `config.rs`, `reconfigure` 355-374       | `config.rs`, `lib.rs` `reconfigure`                                                                   |
| The `appearance` accent is the hover fill of a button, and its corner radius the button's                                                                  | `Look::of` 80-105                        | Not carried over: see "Look"                                                                          |

Differences from Gnoblin's plugin, each with its reason:

- A button acts on a release only if its press began on it, as a header bar's button does; Gnoblin's acted on any release over it.
- A button shows a held-down state that Gnoblin's did not draw; a header's button has one.
- A press on a window button also takes the window (keyboard, raise), as a press on the rest of the bar does; Gnoblin's buttons did not.
- The bar is 33 px (the slim header, `Dim::TitleBar` 32 px, and its hairline), not 28, because that is the header's own height; the
  plugin states no number, it reads the height from the layout of the root.
- The accent and corner radius of Gnoblin's `appearance` object do not reach the bar. A bingux-ui header has no accent in it and its
  buttons are circles whatever the radius. Colour scheme and accent are read as every bingux-ui window reads them
  (`bingux_shell_host::follow`: the portal, `bingux.toml`, `gsettings`, `BINGUX_*` pins).

## Look

The frame is the header bar of a bingux-ui window: the plugin mounts `Screen::new(HeaderBar::new(title).slim(true).trailing(WindowControls))`
(`bar.rs`), the same components and builder calls an application uses, in a bingux-ui embed root as wide as the window. It restates
none of the numbers below; each is the component's own.

| Part                  | Where it comes from                                                                                                                                       |
| --------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Bar height            | `Dim::TitleBar` (32 px at regular density, 44 px at compact; `HeaderBar::slim`); an app header that holds other controls stays `Dim::Header` (48 px)      |
| Fill                  | `Paint::Sidebar`, the chrome tone (`screen.rs`): dark `#2e2e32`, light `#ebebed`                                                                           |
| Hairline              | `Dim::Hairline` 1 px, `Paint::Separator` over `Paint::Bg`, where the screen's content column meets the header; it is in the frame                          |
| Room above the window | the bar and its hairline: 33 px, read from the laid-out root (`Bar::chrome`) and written to `ClientState.inset`                                           |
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
├─ node "resize-handle" ×8               input_mode=capture, yield_to_windows=true; places by Handle::rect
```

The bar's node is a mounted content of `bingux-shell-host` (`MountSpec`): the host makes the `buffer` node under the window, sizes it,
follows its `buffer_scale`, maps the compositor's pointer events to the root, and paints the root when it asks for a frame, writing
only a frame that has damage. `bar.rs` is what the plugin keeps: `BarContent` is the content the host paints (it applies the window's
facts and collects the tree's `WindowRequest`s after each tick), `Bar` the plugin's side.

The plugin also keeps a node named `window-frames-generation` under the root while a generation runs, and sets `decorations_available`
on the seat. `gnoblinctl plugin call window-frames::status` reads the nodes back and the layout of each root: where the three buttons
are and what each is labelled.

### What the root asks of the window

| The root asks (`WindowRequest`)            | The plugin does                                                                                |
| ------------------------------------------ | ---------------------------------------------------------------------------------------------- |
| `DragMove` (a press on the bar's own area) | arms the gesture: the left press held and moved 4 px is `begin_frame_move`, the release `end_drag` |
| `Titlebar { Double }`                      | the std `titlebar_double_click` action                                                         |
| `Titlebar { Middle }`, `{ Right }`         | `titlebar_middle_click`, `titlebar_right_click`                                                |
| `Minimize`, `ToggleMaximize`               | std `minimise`, `maximise` or `unmaximise`                                                     |
| `Close`                                    | the close fade, then the close, and the fade back if the window is still there 1.5 s later     |

The compositor's pointer events reach a `Sink` before the root hears them (`take_press`: focus and raise on every press; where the
press was; the motion and release of the gesture).

## Performance

The frames are drawn on the compositor's one plugin thread, shared with every other plugin, whose budget is 5 ms of CPU a turn
(`design/shell.md`, "Native plugins"). Each window has a bingux-ui root of its own, so the cost is the root's:

- The host warms the process's font caches and text engine on its second turn (`bingux_shell_host::start`); a root made after that
  finds them.
- The plugin builds a window's root in the callback that sees the window (`sync`), lays it out once to read the chrome's height, and
  mounts it. The host paints the root's first frame in a turn of its own and leaves a pane that used the turn's 3 ms slice to the next
  turn, so a first root costs two turns and not one of the sum.
- A bar at rest paints nothing and asks for no frame; a resize or a scale change repaints that bar only, and the host writes the
  picture once with its damage. A window that did not change is not touched.
- Each outermost callback of the plugin is timed on the thread's CPU time (`turns.rs`); one over 5 ms logs `shell: slow turn`. The
  paints are the host's turns, which log `shell: slow turn` and `shell: slow write` the same way. `BINGUX_SHELL_TIMING=1` logs every
  turn.

### Measured

`tests/desktop/perf-window-frames.py OUT.md` writes the table for 1, 5 and 20 windows at output scale 1 and 2: root build, first frame,
one resize step and a refocus (CPU time of the plugin thread in microseconds, median and largest), and the compositor's memory for each
root. It has not been run yet, so there are no figures here: the box the change was built on had a queue of builds ahead of every job.

## Tests

| Test                                                          | What it holds                                                                                                                                                                                      |
| ------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `crates/ui/src/shell/window_chrome_tests.rs`                  | In an embed root: the title and glyphs dim when the host says the window is not active, in both schemes at 1x and 2x, and nothing else does; Restore while maximised; the slim bar is `Dim::TitleBar` tall, a full header 48 px; the requests each press asks for |
| `crates/ui/src/style/tokens.rs`                               | The title bar token holds a window button's target at every density and is 32 px at regular density                                                                                                |
| `shell/host/tests/contract.rs` (mounted contents)             | The shell host mounts a content under a node it does not own, paints it, follows its scale, resizes it, and lets it go with its parent                                                             |
| `shell/plugins/window-frames/tests/contract.rs`               | The model's writes and the handles' rectangles; the bar against an application's title-only header to the pixel in both schemes at 1x and 2x, active and not; the requests a click asks the sink for; nothing painted at rest |
| `shell/plugins/window-frames/src/{gesture,turns}.rs`          | Gestures and turn budget logging                                                                                                                                                                   |
| `tests/desktop/session/test_window_frames.py`                 | Session with real pointer input on both renderers: drag, double, middle and right click, each button, each handle, `frameless`, title, focus, accent, scheme (also a config and gsettings that disagree), refused close, reach, scale 2, titles that fit are not cut, 20 windows |
| `tests/desktop/parity-window-frames.py`                       | The `title_only` example's bar over a terminal's frame in both schemes at 1x and 2x, with numbers                                                                                                  |
| `tests/desktop/perf-window-frames.py`                         | The performance table                                                                                                                                                                              |

## Gaps in Gnoblin

- The seat property `decorations_available` is in Gnoblin's schema (`crates/gnoblin-schema/schema/tree/seat.toml`), but the marker node
  named `window-frames-generation` is not documented anywhere (not in the docs, the schema or the window-frame recipe): it is a private
  detail of Gnoblin's bundled plugin. This plugin depends on it so that a reload between the two frame plugins does not take the seat's
  declaration away. It needs a documented way for a plugin to say "I draw the decorations" (a counted claim on the seat, say). Filed as Gnoblin issue #895.
- No in-process test double for `Host`: a plugin that uses `Host` directly can be tested only in a session, so this plugin keeps its
  decisions (`model`, `gesture`, `bar`) free of the tree and tests them without a compositor.
- `Node::set_pixels` copies the whole picture whatever its damage (`design/shell.md`); a bar's write is the whole bar.
