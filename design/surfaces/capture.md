# Surface: capture

The screenshot and screen-recording tool (`Alt+S`): a selector over every output, a toolbar, a settings page, and a guide that stays up
while a region is recorded. It is the Gnoblin plugin `shell/plugins/capture`; it replaces `CaptureHost.qml`, `CaptureTool.qml`,
`CaptureOptions.qml`, `CaptureOptions.js`, `CaptureOptionRow.qml`, `CaptureRegionMarker.qml` and `RecordingRegion.qml`, and, once Gnoblin
can capture, the Python worker (`capture_service.py`, `capture_backend.py`, `capture_clipboard.py`, `capture-notify.py`,
`capture-launch.py`). The recording indicator in the bar is the top bar's. Line numbers are from `shell/bingux`.

The plugin's block is `bingux-capture`, not `capture`: `capture` is Gnoblin's own section for how a capture treats secure layers
(`crates/gnoblin-config/schema/config.toml`, `[[section]] key = "capture"`), and a block of that name with a `path` is not valid there.

## What the Gnoblin SDK cannot do yet

Checked at the pinned revision and at Gnoblin's head (`69360402d`, 2026-12-19): `crates/gnoblin-core-abi/schema/*.toml`,
`crates/gnoblin-schema/schema/tree/*.toml` and `crates/gnoblin-services-abi/schema/*.toml`, which are every call a plugin has.

| QML needs                                                  | QML                                                                                     | What Gnoblin lacks, with the evidence                                                                                                                                                                                                                                                                                                                                                                                                                                                                    | What the surface does meanwhile                                                                                                                           |
| ---------------------------------------------------------- | --------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| The frozen picture of each output                          | `preview` command; `Image { source: previews[name].plain }` (`CaptureTool.qml:686-699`) | a call that hands a plugin an output's last frame, with and without the cursor, or a node that shows a still of it. The only capture names in the schema are `client.toml:88` (`capture`, the bytes of the last presented frame the capture _protocols_ copy from) and the `Screenshot` consent subject of `dialogs.toml:216`; the compositor's capture sessions (`gnoblin-capture`, `ext-image-copy-capture`, the screen-cast portal) serve Wayland clients and portal callers, and a plugin is neither | the selector shades the live desktop, and the message line says "Live preview" and why, as the QML does when its picture could not be frozen (`:454-455`) |
| A screenshot of a region, a screen or a window into a file | `capture` command, `capture_backend.py:437-570` (grim, a crop of the frozen picture)    | a call that encodes an output, a region or a window to PNG or JPEG at a path                                                                                                                                                                                                                                                                                                                                                                                                                             | the shutter is off (`ready` is false); a take that could be made is announced as `bingux.capture.take` and never is                                       |
| A recording with audio, a trimmed tail                     | `capture_backend.py:603-908` (GStreamer over PipeWire, `ffmpeg -c copy`)                | a recording call with region, frame rate, size limit, quality, audio and a clean stop                                                                                                                                                                                                                                                                                                                                                                                                                    | the recording mode can be chosen and its settings page is complete; the recording guide is drawn by a component that nothing starts yet                   |
| The clipboard, with an image                               | `capture_clipboard.py`                                                                  | any clipboard access for a plugin (no `clipboard`, `selection` or data-device call in the schema)                                                                                                                                                                                                                                                                                                                                                                                                        | the "Copy to clipboard" switch is kept in the preferences and does nothing                                                                                |
| A notification with actions that call back into the plugin | `capture-notify.py` ("Open", "Copy", "Save As…", "Discard", `image-path`, `resident`)   | `notifications.toml` lets a plugin _serve_ notifications and invoke an action of one an application sent (`notification.actions`); no call sends a notification of the plugin's own, with actions, under the shell's app name, and hears the action                                                                                                                                                                                                                                                      | nothing is saved, so nothing is announced                                                                                                                 |
| A folder chooser                                           | `FolderDialog` (`CaptureOptions.qml:25-33`)                                             | a file chooser a plugin can open (`portal_ui.toml:24` is the provider side of `FileChooser`, for a portal caller to be answered, not for a plugin to ask)                                                                                                                                                                                                                                                                                                                                                | the Save to row puts "Choosing a folder needs a file chooser that Gnoblin does not give a plugin yet" at the top; Reset and the stored path work          |
| The window list with sizes                                 | `window.list` of the old socket API                                                     | none: `gnoblin.clients()` has `x`, `y`, `width`, `height`, `title`, `app_id`, `visible`, `minimised` and the focus history                                                                                                                                                                                                                                                                                                                                                                               | the window target is complete: Tab and the pointer choose a window, the highlight is drawn                                                                |
| The selector over the desktop, with a blur under the bar   | `BackgroundEffect`, `BlurRegion` for `bingux-capture-controls`                          | nothing: the host's `look.blur` on the toolbar's node does it                                                                                                                                                                                                                                                                                                                                                                                                                                            | done                                                                                                                                                      |

## Surface

| Surface                     | Band    | Where                                         | Size             | Keyboard | Input               |
| --------------------------- | ------- | --------------------------------------------- | ---------------- | -------- | ------------------- |
| `bingux-capture` (carrier)  | overlay | top left of every output                      | 8x8              | no       | none, draws nothing |
| `bingux-capture` (selector) | overlay | a free card over each output                  | the output       | no       | the whole card      |
| `bingux-capture-controls`   | overlay | a free card on the active output              | 320x176 to 360xH | yes      | the card            |
| `bingux-capture-close`      | overlay | a free card on the toolbar's top right corner | 32x32            | no       | the card            |

The selector is one free card of the host per output (the QML had a layer surface for each), and the toolbar and its close button are two
more, opened after it so that they stack above it. A free card is not closed by a click outside it and takes no grab and no Escape of the
host's, so the tool closes itself: Escape, the close button, the shortcut, another panel. The carrier only tells the plugin the outputs.

The QML's controls window held the toolbar and the close button that overhangs its corner in one input region. A free card is its own
region, so the close button is a card of its own, centred on the toolbar's top right corner and moved with it. It cannot be reached with Tab:
the keyboard belongs to the toolbar's card.

## Selector

`bingux_ui::desktop::capture_overlay` (taxonomy: Containers, Desktop surfaces, "Capture tool") fills one output. The pointer is read
by the plugin (`src/surface.rs`, `src/tool.rs`, `src/region.rs`), which gives the face what to draw.

| Part             | Value                                                                                                                                                                                                       | QML                                   |
| ---------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------- |
| Window shade     | black at 60 % (`captureWindowShade`) over an output that is not active, and over every output for the window target; flat: opaque                                                                           | `:726-730`                            |
| Region shades    | four rectangles round the selection, black at 53 % (`captureRegionShade`), on the active output for the region target; the screen target has none                                                           | `:731-762`                            |
| Border           | 1 px white (`CaptureInk`) on the region, radius 2; for the screen target inset 4 px with radius 12; none for a window                                                                                       | `:837-847`                            |
| Markers          | eight, for the region target: corners 10 px round, edges 28 by 4 and 4 by 28, `Theme.text`, a corner with a 1 px ring of black at 40 %; to the accent over 100 ms while the pointer is on one (or holds it) | `CaptureRegionMarker.qml`, `:872-906` |
| Edge line        | a 2 px accent line along an edge handle's hit area (the border less 32), fading in over 100 ms with the marker                                                                                              | `:920-938`                            |
| Hit areas        | corners 32 by 32, edges the whole border less 32 by 32; the corners above the edges, the handles above the inside, the inside above the rest                                                                | `:910-918`                            |
| Size label       | `W × H`, 28 high, padding 12, radius 12, `popupSurface`, 12 px white; centred on the region, 36 px above its border, or 12 px inside when the region is within 40 px of the output's top                    | `:972-988`                            |
| Window highlight | the chosen window cut to the output: the accent at 30 %, a 3 px accent edge, radius 8; a 64 px icon over a title (18 px medium, white, two lines, centred, 360 wide at most)                                | `:798-836`                            |
| Message          | 12 px text, centred, 44 px from the top, 640 wide at most; only on the active output                                                                                                                        | `:990-1002`                           |

Pointer: a press outside the selection starts a region (2 by 2, held inside, the output's last pixel is the border), a drag grows it
in both directions, a press inside moves it (snapping to the border at the output's last pixel), a press on a handle moves only that
handle's edges, and a press on another output makes it the active one with a new region there. The cursor is a cross outside the
region, an open hand inside it, a closed hand while moving, and the handle's resize arrow. With the window target the window under the
pointer is the chosen one; a click chooses it. Every rule is in `src/region.rs` and `src/tool.rs` with the QML's arithmetic.

## Toolbar

`bingux_ui::desktop::capture_toolbar` on its own host card (`popup_card(..).draw(ChromeDraw::Host)` on `DeskPaint::Panel`, the card's
radius 20, outline, outer stroke and blur from the host). 320 by 176 with the compact page; 360 by the settings height with the
settings page; 24 px above the bottom of the output and centred until it is dragged, then held 24 px inside the output
(`CaptureTool.qml:1061-1089`, `src/layout.rs`).

| Part             | Value                                                                                                                                                                                                                                 | QML                         |
| ---------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------- |
| Compact page     | 288 by 144 at (16, 16); a row of three target buttons, 80 high, 8 apart, each a control surface (12 px) with a 24 px icon over a 12 px name; the chosen one is on `hover`; Window is dimmed while the recorder cannot capture windows | `:1159-1219`                |
| Mode pill        | 76 by 32, `elevated`, radius 16, two 35 by 26 buttons (the chosen one `text`, the other `hover` under the pointer), 16 px icons                                                                                                       | `:1225-1270`                |
| Shutter          | 48 px, a 2 px ring in `text`, a 34 px disc: `text` for a picture, `recordingIndicator` for a video; 0.85 under the pointer, 0.65 pressed; 40 % when it cannot be pressed                                                              | `:1271-1299`                |
| Cursor, settings | 36 by 36, radius 8, 18 px icons, 4 apart at the row's right; the chosen one on `hover`                                                                                                                                                | `:1300-1318`                |
| Close button     | 32 px circle on its own card, fill #242424 (#363636 hovered, #424242 pressed), 1 px outline, 18 px icon                                                                                                                               | `:1135-1158`                |
| Settings page    | 360 wide, 16 px in, 12 px between its rows, a scroll view whose controls are 14 px short of the right so the scroll bar does not move them (`CaptureOptions.qml`)                                                                     | `CaptureOptions.qml`        |
| Page rows        | back button 36 and the title (14 px semibold); sound switches 56, pointer and clipboard switches 48; choices (a 12 px muted label over a 36 px rail); Save to 64; Advanced 48 with a chevron that turns 90°                           | `CaptureOptions.qml:49-200` |

The settings page's height is the sum of its rows (`capture_settings_height`: 455 for a screenshot, about 518 for a recording, as the
spec has them), held to the output's height less 64.

## Motion

| What              | Property           | From       | To                | Duration | Curve    | When                                    | QML                                         |
| ----------------- | ------------------ | ---------- | ----------------- | -------- | -------- | --------------------------------------- | ------------------------------------------- |
| Marker, edge line | colour, opacity    | text       | accent            | 100 ms   | OutCubic | the pointer comes on or leaves a handle | `CaptureRegionMarker.qml:14-18`, `:926-931` |
| Toolbar dim       | card opacity       | 1          | 0.25              | 100 ms   | OutCubic | a press is held on the region           | `:1065-1075`                                |
| Page swap         | `settingsProgress` | 0          | 1                 | 160 ms   | OutCubic | the settings toggle                     | `:1090-1095`                                |
| Card growth       | size and place     | 320 by 176 | 360 by H          | 180 ms   | OutCubic | the same                                | `:1096-1107`                                |
| Settings height   | card height        | now        | the page's height | 180 ms   | OutCubic | a row appears or goes                   | `:1085-1088`                                |

All are 0 under reduced motion and on a renderer with no `program` effects. The marker's are repainted by the face; the dim is a
compositor-side timed write on the two cards; the three numbers of the pages are the plugin's (`Tween` in `src/layout.rs`), which resizes
and moves the card once for each frame and gives the face the pages' progress: the card is a node of the host, so the plugin steps it, as
`ShellPopup`'s sizes were steps of the QML's `Behavior`. The page that is not shown is laid out where the output has it, so it does not ride the
card's moving edge (`:1160-1167,1329-1333`).

## Tooltips

The mode buttons, the shutter, the cursor and settings toggles and the close button have the QML's tooltips (`ShellTooltip`): "Screenshot",
"Recording", "Take screenshot (Enter)" or "Preparing capture…" while the recorder is not up (always, for now), "Mouse cursor included" or
"hidden", "Capture settings" and "Cancel (Esc)". The bubble is `tooltip_bubble`, in a free card of its own that takes no pointer
(`src/tip.rs`): it comes after 500 ms of rest, at once when the pointer goes to another button while one is up, hangs 3 px over the button
(under it when there is no room), and fades out over 160 ms. The target buttons and the settings page's controls have none in the QML either.

## Keys

All keys of the toolbar's card go to the tool (`src/surface.rs`, `Core::key`) before the tree.

| Key            | Does                                                                                                                                                 |
| -------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------- |
| Escape         | from the settings page back to the toolbar; from the toolbar close (not repeated)                                                                    |
| Return, Enter  | the shutter, when the settings page is not up and no press is held on the region (not repeated); silent while the shutter is off                     |
| Tab, Shift+Tab | with the window target: the next and the previous window, wrapping, and the toolbar moves to the output the window is on; otherwise the tree's focus |
| Arrows         | with the region target and no toolbar button holding the keyboard: the region moves 1 px, 10 with Shift, held inside the output                      |

The QML's arrows reach the region only while the toolbar's root item has the focus, which a click on a button or Tab to one takes away. The plugin
cannot ask the tree which button holds the focus, so it counts a Tab and a press inside the toolbar as taking it, and a press on the selector as giving it back.
A press on the toolbar's background (which drags it) counts too, where the QML's does not.

## Data

| What        | Where                                                                       | Notes                                                                                                     |
| ----------- | --------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------- |
| Preferences | `$BINGUX_CAPTURE_SETTINGS_PATH`, else `$XDG_CONFIG_HOME/bingux/capture.ini` | `[capture]`, the thirteen keys the QML's Qt settings wrote, other sections left alone, written atomically |

## Exports and events

`capture::open`, `capture::open_options`, `capture::close`, `capture::status` (JSON), `capture::options` (JSON of the preferences),
`capture::configure` (a JSON object of preferences and a `region`; checked whole, then applied; the answer is the status or `{"error"}`),
`capture::show` (a kind and a target, then open), `bingux.capture.take` (a capture was asked for; never while `ready` is false),
and `bingux.panel.opened` / `closed` with `"capture"`. Another panel opening closes the tool, as `closePanelsExcept` did.

The request modes of the QML (`requestInteractive`, `requestDesktop`, `requestResult`, `cancelRequest`), which a portal caller used to be
given a screenshot's path, are not here: they return a file and have nothing to return one with. When Gnoblin can capture they go on the
same `take`.

## Not done

- A capture, a recording, the clipboard, the saved notification and its actions, the folder chooser, above.
- The recording guide is a component (`capture_guide`) that nothing shows: a region is never recorded.
- The close button cannot be reached with Tab. The QML's is in the toolbar's window, so Tab walks to it. Here it is a card of its own, and the
  keyboard is the toolbar's: the plugin cannot tell from outside the tree that Tab left its last button, so it cannot hand the keyboard over.
- The countdown, "Starting…", "Saving…" states of the bar's indicator: they need a capture to be in.
- Multi-output toolbars with different scales were not drawn at fractional scales.

## Tests

- `src/region.rs`, `src/options.rs`, `src/state.rs`, `src/tool.rs`, `src/layout.rs`, `src/store.rs`: the geometry, the preferences and their file,
  the phases, the session of the selector (draw, move, resize, handle hover, windows, the keys) and the toolbar's places and tweens.
- `crates/ui/src/desktop/tests.rs`: the components at 1x and 2x in both schemes and the flat palette (shades, border, markers, label,
  highlight, the guide, the toolbar's boxes and the settings page's rows).
- `tests/contract.rs`: the cards against Gnoblin's test compositor: the selector over each output, the toolbar and its close button, the
  page swap and the card's growth, Escape, the keys, a drag of the toolbar and of the region, the exports.
- `tests/desktop/session/test_capture.py`: the plugin loaded by a headless Gnoblin with real input and screenshots.
