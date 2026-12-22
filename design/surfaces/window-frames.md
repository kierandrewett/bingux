# Window frames

The titlebar and the resize handles of every window the compositor frames, as a native Gnoblin plugin drawn with bingux-ui.
Plugin: `shell/plugins/window-frames` (`bingux-window-frames`). Component: `bingux_ui::shell::FrameBar` and its parts
(`crates/ui/src/shell/frame_bar.rs`). Use and settings: `docs/window-frames.md`.

Gnoblin bundles a `window-frames` plugin that draws a 28 px titlebar and the handles with iced. Bingux replaces it: a window
framed by the compositor (a terminal, a Qt program, anything that honours server-side decorations) gets the titlebar a bingux-ui
window draws for itself. There is no QML reference: the shell never drew frames. The behaviour is Gnoblin's plugin's, the look is
`HeaderBar` with `WindowControls`.

Gnoblin no longer has the protocol the old GTK helper served: `gnoblin_window_frame_v1` was deleted and the `frame-renderers`
setting is refused (`crates/gnoblin-wayland/tests/protocols.rs`, `the_deleted_window_frame_global_is_not_advertised`;
`crates/gnoblin-config/tests/validation.rs:226`). `helpers/frame`, its Makefile and installer lines, the `bingux-frame` launcher, its
packaging entries and the `frame-renderers` and `frame` settings of `gnoblin/bingux.lua` are removed with this plugin.

## Behaviour

What the plugin does, from Gnoblin's `plugins/window-frames/src` (`lib.rs` unless a file is named), and where it is here
(`shell/plugins/window-frames/src`).

| Behaviour                                                                                                                                                                          | Gnoblin                                                          | Here                                                                                     |
| ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------- | ---------------------------------------------------------------------------------------- |
| A frame for every window whose `decoration` is `server`, none for one whose node has the tag `frameless`; a window that stops matching loses its frame and its room                | `sync` 446-464, 134-140                                          | `frame.rs` `sync`, `frameless`                                                           |
| The seat is told a plugin draws decorations while a generation runs; a reload starts the new generation before the old retires, and the last one gives the room back (marker node) | `main` 291-353, `retire` 410-430                                 | `lib.rs` `install`, `retire` (the marker has Gnoblin's name, see "Gaps")                 |
| The bar's height is the room the layout leaves above the content (`ClientState.inset`); fullscreen has none                                                                        | `write_inset` 561-583                                            | `frame.rs` `write_inset`, `model.rs` `update` (49 px, 0 when fullscreen)                 |
| A press of any button takes the window: focus, and raise unless `raise_on_click` is off                                                                                            | `take_press` 833-846                                             | `input.rs` `take_press`                                                                  |
| A left press held and moved 4 px is the std move drag from where it went down; a maximised or snapped window floats first; the release ends it and a drop on an edge tiles         | `bar_motion` 848-881, `bar_release` 883-897, `DRAG_THRESHOLD` 63 | `gesture.rs` `Bar::motion`, `started`, `release`; `input.rs` `bar_motion`, `bar_release` |
| Two left presses within 400 ms are a double click; a press that became a move is not the first of one                                                                              | `on_bar` 782-824, `DOUBLE_CLICK` 61                              | `gesture.rs` `Bar::press`, `started`                                                     |
| A double, middle or right click does what `WindowState.titlebar_double_click`, `titlebar_middle_click` and `titlebar_right_click` say: maximise or restore, lower, minimise, menu  | `on_bar`, `run_action` 899-925                                   | `input.rs` `on_bar`, `run_action`                                                        |
| Minimise, maximise (restore on a maximised window), close; each node's `label` is its glyph's icon name, and `tags` say `hover`                                                    | `Button` 143-172, `place` 585-666, `on_button` 927-959           | `model.rs` (labels and tags), `input.rs` `on_button`                                     |
| Close fades the window out over 180 ms to 0.92 of its size, then asks it to close, and fades it back in over 120 ms if it is still there 1.5 s later; a second close does nothing  | `close` 1006-1049, 55-59                                         | `input.rs` `close`, `gesture.rs` `Closing`                                               |
| Eight handles, reaching `resize-reach` (20 px) outside the window, giving way to windows (`yield_to_windows`), each showing its resize cursor while the pointer is over it         | `ResizeHandle` 175-228, `build` 466-539, `on_handle` 961-987     | `model.rs` `Handle`, `frame.rs` `build`, `input.rs` `on_handle`                          |
| A press on a handle starts the std resize drag from its corner or side; the release ends it                                                                                        | `on_handle`                                                      | `input.rs` `on_handle`                                                                   |
| No handles on a maximised, tiled or fullscreen window                                                                                                                              | `write_places` 668-693                                           | `model.rs` `write_places`                                                                |
| `resize-reach` (1 to 64) in the plugin's block, read at start and again on a saved change; a mistake is reported with its line and keeps the default                               | `config.rs`, `reconfigure` 355-374                               | `config.rs`, `lib.rs` `reconfigure`                                                      |
| A resize writes places and draws nothing; a title wider than its room is drawn once for each width it shows                                                                        | `look.rs`, `place`                                               | `model.rs`, `painter.rs` (see "Performance")                                             |
| The `appearance` accent is the hover fill of a button, and its corner radius the button's                                                                                          | `Look::of` 80-105                                                | Not carried over: see "Look"                                                             |

Differences from Gnoblin's plugin, each with its reason:

- A button acts on a release only if its press began on it, as a header bar's button does; Gnoblin's acted on any release over it.
- A button shows a held-down state (`pressed`, `FrameButtonState::Pressed`) that Gnoblin's did not draw; a header's button has one.
- The bar is 49 px, not 28, because that is the header's height and its hairline.
- The accent and corner radius of Gnoblin's `appearance` object do not reach the bar. A bingux-ui header has no accent in it and its
  buttons are circles whatever the radius. Colour scheme and accent are read as every bingux-ui window reads them
  (`bingux_shell_host::follow`: the portal, `bingux.toml`, `gsettings`, `BINGUX_*` pins).

## Look

From `crates/ui/src/shell/window.rs` (`HeaderBar`, `WindowControls`) and `screen.rs`, which fills the header and draws the hairline.
The component takes each number from the same token or the same function, so the two cannot drift: `window_control_face` and
`header_title` are shared (`window.rs` 481-527), and `shell/frame_bar_tests.rs` compares the two pixel by pixel.

| Part                  | Header bar                                                                                                                                               | Frame bar                                                                                                 |
| --------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------- |
| Bar height            | `Dim::Header`, 48 px (`style/recipes.rs:226` `HEADER`, `tokens.rs:880`)                                                                                  | `FrameMetrics::bar`, `Dim::Header`                                                                        |
| Fill                  | `Paint::Sidebar`, the chrome tone (`screen.rs:210-213`): dark `#2e2e32`, light `#ebebed`                                                                 | `FramePart::Fill`: the same                                                                               |
| Hairline              | `Dim::Hairline` 1 px, `Paint::Separator` over `Paint::Bg`, where the content column meets the header (`screen.rs:159-161`)                               | The last row of `FramePart::Fill`, over `Paint::Bg` (the window's content is under the bar, not the page) |
| Frame height          | 48 + 1                                                                                                                                                   | `FrameMetrics::height` 49: `ClientState.inset`                                                            |
| Title type            | `EMPHASIS`: `TextSize::Md`, semibold, `Ink::Text` (`typography.rs:325`; `window.rs:269`)                                                                 | `header_title(EMPHASIS)`, the same function                                                               |
| Title place           | centred on the bar, clear of the buttons by the cluster, `S2` and `S1` (`window.rs:214`); from the start when it cannot be centred (`window.rs:220-236`) | `FrameMetrics::layout`, `place_title`: the same arithmetic; compared by the tests                         |
| Title overflow        | one line, ellipsis (`window.rs` `header_title`)                                                                                                          | the same; the title picture is drawn at the width it shows                                                |
| Window buttons        | `WindowControls`: three `WindowControl`, `S1` (4 px) apart, last one `S2` (8 px) from the edge (`window.rs:381`, `HEADER` `px(S2)`)                      | `FrameMetrics::layout`: the same places                                                                   |
| Button                | 24 px circle (`Dim::WindowControl`, `Radius::Pill`), 16 px glyph (`IconSize::Control`), target 32 px (`Dim::WindowControlTarget`)                        | `window_control_face`; node of 32 px                                                                      |
| Hover and press       | `surface(Paint::Transparent, hover, press)`: the hover layer, then the press layer                                                                       | `FrameButtonState::{Rest, Hovered, Pressed}`                                                              |
| Close                 | `Paint::Danger` under the pointer and darker held, glyph `Paint::OnDanger`                                                                               | the same                                                                                                  |
| Glyphs                | `Icon::WindowMinimize`, `WindowMaximize`, `WindowRestore`, `WindowClose`                                                                                 | the same icons                                                                                            |
| Not the active window | no look (a window does not know the focus of the others)                                                                                                 | title and glyphs in `Ink::Muted` / `Paint::Muted`; the fill is the same                                   |
| Schemes, scales       | the window's tokens, at its scale                                                                                                                        | the desktop's scheme and accent, live; one root at the output's scale                                     |

## Node layout

```
window                                  (the client's content, at the window's x y)
├─ buffer "titlebar"    placement=frame  x 0, y -49, width W, height 49; label = the window's title
│                       picture: FramePart::Fill, 1 logical px wide, stretched over the bar
│  ├─ buffer "title"    input=false      x, y 0, width = the title's width at the room it has, height 48
│  ├─ buffer "window-button"  ×3         x y by FrameLayout, 32 x 32; label = glyph icon name; tags hover, pressed
├─ node "resize-handle" ×8               input_mode=capture, yield_to_windows=true; places by Handle::rect
```

The plugin also keeps a node named `window-frames-generation` under the root while a generation runs, and sets `decorations_available`
on the seat. `gnoblinctl plugin call window-frames::status` reads all of this back from the tree.

## Performance

The frames are drawn on the compositor's one plugin thread, shared with every other plugin, whose budget is 5 ms of CPU a turn
(`design/shell.md`, "Native plugins"). One bingux-ui root for each window would build 20 roots (6 to 40 ms each on a busy machine) and
paint the whole bar on every resize. The plugin follows Gnoblin's design instead, on bingux-ui parts:

- One painter, one root for the plugin (`painter.rs`). Its content is the `FramePart` it was last asked for; its size is the part's.
  `Painter::picture(part, size, scale)` returns the kept picture, or draws one.
- Pictures are kept for (part, size, scale) and dropped when the colour scheme or accent changes (512 at most, then emptied). Twenty
  windows share the fill, the three buttons in each state and the muted and lit looks; each distinct title is drawn once.
- A resize writes the places that changed (`FrameModel::update`): the bar's width, the title's x, the buttons' x, the handles' rectangles. It
  puts no picture on any node and draws none. The fill is one logical pixel wide; the compositor stretches it. A title wider than
  its room is drawn once for each width it shows, as Gnoblin's was; a title that fits is drawn once.
- Hover, press, focus, scale and a new title draw only their own picture (`model.rs` tests).
- Each outermost callback is timed on the thread's CPU time (`turns.rs`), picture writes apart; one over 5 ms logs `shell: slow turn` and
  one over the write budget `shell: slow write`, as the host's turn does. `BINGUX_SHELL_TIMING=1` logs every turn that drew.
- The root, fonts and icons are built when the plugin loads (`Painter::warm`), not in the callback of the first window.

Measured figures are under "Measured".

## Tests

| Test                                                 | What it holds                                                                                                                                                                                                                                                 |
| ---------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `crates/ui/src/shell/frame_bar_tests.rs`             | Component: the frame bar equals a header bar in both schemes at 1x and 2x for rest, hover and pressed of each button, the muted look, restore; the parts alone are the bar                                                                                    |
| `shell/plugins/window-frames/tests/contract.rs`      | Plugin contract with the real painter: writes and pictures per change, no picture on a resize, shared pictures, handle rectangles, the pieces laid over each other are the frame bar                                                                          |
| `shell/plugins/window-frames/src/{gesture,turns}.rs` | Gestures: drag threshold, double click, release, close state; turn budget logging                                                                                                                                                                             |
| `tests/desktop/session/test_window_frames.py`        | Session with real pointer input on both renderers: drag, double click, middle and right click, each button and its states, each handle, yielding to a window, `frameless`, title, focus, accent, scheme, refused close, reach and reload, scale 2, 20 windows |
| `tests/desktop/parity-window-frames.py`              | A bingux-ui program's bar over a terminal's frame in both schemes at 1x and 2x, with numbers                                                                                                                                                                  |

## Measured

`shell/plugins/window-frames/tests/contract.rs`, `twenty_windows_draw_their_shared_parts_once_and_a_title_each`, release build, CPU time of the
plugin thread, on a busy shared machine (load average about 20 on 8 cores), so the figures are upper bounds:

| Scale | 20 windows opened | Slowest window | Refocus of all 20 | Resize of all 20 |
| ----- | ----------------- | -------------- | ----------------- | ---------------- |
| 1x    | 7.6 ms            | 1.25 ms        | 4.3 ms            | 0.02 ms          |
| 2x    | 9.0 ms            | 1.14 ms        | 5.2 ms            | 0.02 ms          |

A resize draws no picture. The root, fonts, icons and the glyphs of an ordinary title are warmed when the plugin loads
(`Painter::warm`), so the first window does not pay for them.

## Gaps in Gnoblin

- The seat property `decorations_available` is in Gnoblin's schema (`crates/gnoblin-schema/schema/tree/seat.toml`), but the marker node
  named `window-frames-generation` is not documented anywhere (not in the docs, the schema or the window-frame recipe): it is a private
  detail of Gnoblin's bundled plugin. This plugin depends on it so that a reload between the two frame plugins does not take the seat's
  declaration away. It needs a documented way for a plugin to say "I draw the decorations" (a counted claim on the seat, say). Filed as Gnoblin issue #895.
- No in-process test double for `Host`: a plugin that uses `Host` directly can be tested only in a session, so this plugin keeps its
  decisions (`model`, `gesture`, `painter`, `turns`) free of the tree and tests them without a compositor.
- `Node::set_pixels` copies the whole picture whatever its damage (`design/shell.md`).
