# Surface: capture

The screenshot and screen-recording tool (`Alt+S`): a selector over every output, a toolbar, a settings page, and a recording
indicator. The QML is `CaptureHost.qml`, `CaptureTool.qml`, `CaptureOptions.qml`, `CaptureOptions.js`, `CaptureOptionRow.qml`,
`CaptureRegionMarker.qml`, `RecordingRegion.qml` and the Python worker (`capture_service.py`, `capture_backend.py`,
`capture_clipboard.py`, `capture-notify.py`, `capture-launch.py`). The recording indicator in the bar is the top bar's.

Written so far: `shell/plugins/capture`, a library with the geometry, the preferences and the state machine, all tested. Not written: the
overlay, the toolbar, the settings page and the plugin entry. Their facts are in the QML: the overlay at `CaptureTool.qml:657-1002`, the
toolbar at `:1003-1391` and the settings page in `CaptureOptions.qml`.

## What the Gnoblin SDK cannot do yet

None of the SDK's modules (`gnoblin.model`, the services, the std library; the pinned revision and Gnoblin's head have the same) lets a
plugin read the pixels of an output or a window, write a file from them, or record. The compositor has capture sessions
(`gnoblin-capture`, `ext-image-copy-capture`, the screen-cast portal), but they serve Wayland clients and portal callers. A plugin
is not one, and the shell does not become one to get round it (the QML's worker is a Python process that drives `grim`, the Mutter
screen-cast interface, GStreamer and the portal).

| QML needs                                                    | QML                                                                                             | What Gnoblin lacks                                                                                                  |
| ------------------------------------------------------------ | ----------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------- |
| The frozen picture of each output                            | `preview` command, `Image { source: previews[name].plain }` (`CaptureTool.qml:686-699`)         | a call that hands a plugin an output's last frame (with and without the cursor), or a node that shows a still of it |
| A screenshot of a region, a screen or a window into a file   | `capture` command, `capture_backend.py:437-570` (grim, crop of the frozen picture, screen-cast) | a call that encodes an output, a region or a window to PNG or JPEG at a path                                        |
| A recording with audio, a trimmed tail                       | `capture_backend.py:603-908` (GStreamer over PipeWire, `ffmpeg -c copy`)                        | a recording call with region, frame rate, size limit, quality, audio and a clean stop                               |
| The window list with sizes and buffer sizes                  | `window.list` of the old socket API                                                             | none: the tree's `window` nodes have it; not yet read here                                                          |
| The clipboard, with an image                                 | `capture_clipboard.py`                                                                          | any clipboard access for a plugin                                                                                   |
| The selector over the desktop, with a blur under the toolbar | `BackgroundEffect`, `BlurRegion` for `bingux-capture-controls`                                  | the host's `look.blur` on a node is enough: nothing missing                                                         |
| Saved and failed notifications with actions                  | `capture-notify.py`                                                                             | a notification with actions that call back into a plugin (the notifications service has none)                       |
| A folder chooser                                             | `FolderDialog` (`:663`)                                                                         | a file chooser a plugin can open                                                                                    |

Until the first four exist the selector has nothing to show behind its shade except the live desktop, which is the QML's own fallback ("Live
preview", the `message` line) and the mode recordings use. The shutter has nothing to call.

## Done

- `region.rs`: the default region (`resetRegion`: 384, 216, 1152 by 540 on 1080p), press and draw (`edgeCoordinate`, the 2 by 2 minimum), move
  with edge snapping, the eight handles and what each moves, the arrow nudge, the size label and where it sits, and the check a
  `configure` request's region must pass. `src/region.rs` tests each against the QML's arithmetic.
- `options.rs`: the thirteen settings with their choices and defaults, the INI file as Qt wrote it (`[capture]`, the same keys, other sections
  left alone), and `validate`, which refuses a request whole before any of it applies (`CaptureOptions.js`).
- `state.rs`: the phases, `busy`, what the shortcut does in each (stop, cancel, close, open) and what Escape goes back to.

## To do, with the QML's numbers

- **Overlay** per output (`bingux-capture`, top layer, all edges, no exclusive zone, no keyboard): the shade of the frozen picture,
  `captureRegionShade` outside the region, `captureWindowShade` for a window, the 1 px white border, eight handles (corners 10 px, edges
  28 by 4, 32 px hit areas, 100 ms accent), the size label (28 high, radius 12), the window highlight (`captureHighlight`, 3 px accent, radius 8,
  64 px icon and a two-line title), the message line at `barHeight + padding`.
- **Toolbar** on the active output (`bingux-capture-controls`, overlay, the keyboard): compact 320 by 176 at the bottom centre 24 px up, expanding to
  360 by the settings height over 180 ms, the pages swapping over 160 ms with a 12 px slide, dimmed to 25 % over 100 ms while a region is dragged,
  draggable by its background within 24 px of the output's edges, the close button on its top right corner.
  Target buttons, mode pill, shutter, cursor and settings buttons as in `CaptureTool.qml:1159-1321`.
- **Settings page** as in `CaptureOptions.qml`.
- **Recording guide** (`RecordingRegion.qml`): a 20 % shade starting under the bar, a white outline at the region plus 1 px, markers outside it, click-through.
- **Plugin entry**: `Alt+S`, the `capture::*` exports for what `binguxctl capture` asked of the IPC target (`options`, `configure`, `open`, `show`, `take`, `stop`, `cancel`,
  the portal-style requests and `status`), `bingux.panel.opened` and `closed` with `"capture"` (opening closes the other panels, and the sidebar and the
  notifications take no input while it is open).
- The bar's recording indicator reads the recording state through plugin events; the top bar's port owns the indicator.

## Why a worker could stay a program

Encoding a recording must not run on the compositor's plugin thread. When Gnoblin offers a recording call, the encoder is Gnoblin's own
process; if it offers frames instead, the encoder is a program the plugin starts and talks to over a pipe, and it stays a program for that reason.

## Tests

`src/region.rs`, `src/options.rs` and `src/state.rs` have unit tests; the session scenarios and parity wait for the overlay.
