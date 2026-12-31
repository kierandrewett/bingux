# Surface: capture

The screenshot and screen-recording tool (`Alt+S`): a selector over every output, a toolbar, a settings page, and a guide that stays up
while a region is recorded. It is the Gnoblin plugin `shell/plugins/capture`; it replaces `CaptureHost.qml`, `CaptureTool.qml`,
`CaptureOptions.qml`, `CaptureOptions.js`, `CaptureOptionRow.qml`, `CaptureRegionMarker.qml` and `RecordingRegion.qml`, and the Python worker
(`capture_service.py`, `capture_backend.py`, `capture_clipboard.py`, `capture-notify.py`, `capture-launch.py`), which `bingux-shell-client` does
in Rust. The recording indicator in the bar is the top bar's. Line numbers are from `shell/bingux`.

The plugin's block is `bingux-capture`, not `capture`: `capture` is Gnoblin's own section for how a capture treats secure layers
(`crates/gnoblin-config/schema/config.toml`, `[[section]] key = "capture"`), and a block of that name with a `path` is not valid there.

## What Gnoblin offers a client program

A plugin has no call that reads an output's pixels, writes a file, owns the clipboard or sends a notification (every call it has is in
`crates/gnoblin-core-abi/schema/*.toml`, `crates/gnoblin-schema/schema/tree/*.toml` and `crates/gnoblin-services-abi/schema/*.toml`;
none of them is a capture). A _client program_ of the compositor has all of it, through standard protocols. The tool takes that route,
so Gnoblin gets no new API for it. Sources are at the revision the shell is pinned to (`05f620cd`, 2026-12-20) and were checked
again at Gnoblin's head (`69360402d`, 2026-12-19).

| What                                 | Standard route Gnoblin serves                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   | Used here                                                                                                                         |
| ------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------- |
| Screenshots of an output or a window | `ext-image-copy-capture-v1` with `ext-image-capture-source-v1` (an output source and a foreign-toplevel source): `crates/protocols/ext-image-copy-capture-v1/src/lib.rs:84`, `crates/protocols/ext-image-capture-source-v1/src/lib.rs:25`, the rules in `crates/gnoblin-wayland/src/protocols/capture_image_copy.rs:11,59` (shared memory `argb8888` and `xrgb8888`; a GPU buffer only where the backend can write one, so not on the software renderer). An output's buffer is the output at its scale (`capture_shared.rs:1269`); a window's is its rectangle on its output (`capture_shared.rs:1280`) and a window is named by its toplevel identifier, `gnoblin-` and the window id in 16 hex digits (`crates/gnoblin-types/src/ids.rs:128`, `crates/protocols/ext-foreign-toplevel-list-v1/src/lib.rs:39`) | **yes**: the worker, over `ext_output_image_capture_source_manager_v1` and `ext_foreign_toplevel_image_capture_source_manager_v1` |
| The same, the older protocol         | `wlr-screencopy-unstable-v1`: `crates/protocols/zwlr-screencopy-v1/src/lib.rs:60`, `crates/gnoblin-wayland/src/glue/zwlr_screencopy_v1.rs` (what `grim` uses)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   | no: the same pictures as above, and no window source. The session tests read the screen with `grim`, to compare                   |
| Screen recording                     | the same protocol, a frame at a time (a frame into shared memory is copied when it is asked for: `capture_image_copy.rs:11`), or the ScreenCast portal with a PipeWire node (`crates/gnoblin-pipewire-export/src/lib.rs:1`, `crates/xdg-desktop-portal-gnoblin/src/iface/capture.rs`, `docs/guides/desktop-services.md:109`)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    | **yes**, frames over the protocol into GStreamer's H.264 encoder; see "Why not the portal"                                        |
| Who may capture                      | any connection on `WAYLAND_DISPLAY` that is not sandboxed sees the capture globals (`crates/protocols/api/src/access.rs:23`, `Global::ImageCopyCapture`); a sandboxed one does not. `docs/troubleshooting.md:217`: "Every program on `WAYLAND_DISPLAY` can capture the screen"                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  | the worker is an ordinary program                                                                                                 |
| Clipboard, with an image             | `ext-data-control-v1` (`crates/protocols/ext-data-control-v1/src/lib.rs:38`) and `wlr-data-control-unstable-v1` (`zwlr-data-control-v1/src/lib.rs:33`), the focus-independent way to own a selection; `wl_data_device_manager` (`wl-data-device-manager/src/lib.rs:67`) needs a focused surface of its own. Both are unprivileged globals unless the configuration turns `ext-data-control` off (`crates/gnoblin-config/schema/config.toml:98`)                                                                                                                                                                                                                                                                                                                                                                 | **yes**: `bingux-image-clipboard`, the C program the QML worker started (`helpers/image-clipboard`)                               |
| Typing into the focused app          | `zwp_input_method_v2` with `zwp_text_input_v3` (`zwp-input-method-v2/src/lib.rs:41`, `zwp-text-input-v3/src/lib.rs:71`; a `commit_string` reaches the focused text input, an input method that binds late is replayed what the field enabled: `zwp-text-input-v3/src/lib.rs:15,28`), and `zwp_virtual_keyboard_v1` (`zwp-virtual-keyboard-v1/src/lib.rs:79`: key events with an uploaded keymap). Neither is privileged (`access.rs:137`)                                                                                                                                                                                                                                                                                                                                                                       | see `emoji.md`: the input method                                                                                                  |
| A screenshot through the portal      | `org.freedesktop.impl.portal.Screenshot`: the whole output only, written to the Pictures folder; an interactive request is refused after the consent dialog; a caller with no app ID is asked every time (`crates/xdg-desktop-portal-gnoblin/src/iface/capture.rs:1`, `docs/guides/desktop-services.md:87,105`)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 | no: a region, a window and a frozen picture are not in it                                                                         |
| A notification with buttons          | `org.freedesktop.Notifications` on the session bus, which Gnoblin serves for the notification plugin; the buttons come back as `ActionInvoked`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  | **yes**, from the worker, as `capture-notify.py` did                                                                              |
| A folder chooser                     | `org.freedesktop.portal.FileChooser`, which Gnoblin does not serve and routes to another backend (`docs/guides/desktop-services.md:96`)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         | **yes**, from the worker, when a backend that serves it is installed                                                              |
| The windows and their sizes          | `gnoblin.clients()` in the plugin (`x`, `y`, `width`, `height`, `title`, `app_id`, `id`)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        | the plugin, as before                                                                                                             |

What the QML's Python worker used (`capture_backend.py`): `grim` for the frozen pictures and screenshots (`wlr-screencopy`), the
GNOME Mutter ScreenCast service or the ScreenCast portal with `pipewiresrc` for windows and recordings, GStreamer and `ffmpeg -c copy`
to encode and trim, `canberra-gtk-play` for the shutter, `pactl` for the sound, the old Gnoblin socket's `window.list` for the window
picker, the portal's FileChooser for Save As, and `ext-data-control` (or GDK) for the clipboard.

### Why a separate program

A plugin is a library inside the compositor's process. It cannot be a Wayland client of its own compositor (it would wait on itself),
and what a capture does (copy frames, encode a PNG, a JPEG or H.264, write a file, wait on the clipboard and the session bus) must not
run on the thread that draws the desktop and answers every client. So the plugin starts `bingux-shell-client` for each job through the
compositor (`Host::command`): the program has the session's display, ends with the session, and a crash of it is a failed capture and
not a crashed desktop. The same program types the emoji picker's choice (`emoji.md`).

### Why not the portal

The ScreenCast portal is the route a sandboxed app has, and the worker could use it for recordings, but for this tool it is the worse
one: Gnoblin asks the user before every share when the caller has no app ID (`docs/guides/desktop-services.md:87`), which a shell's own
screenshot key would hit every time; the Screenshot portal has no region or window; and a PipeWire client in the worker would be one
more dependency to get the same frames the compositor already hands over. The QML's preference "Capture backend: Desktop portal" is
therefore not offered here: it had no route behind it, so choosing it made every capture fail. The QML's route was a Python worker that
asked the portal for a ScreenCast session and read the PipeWire node (`capture_backend.py:571-660`); this tool's worker has neither a
portal client nor a PipeWire reader, and the consent prompt above is the Gnoblin half of the gap. This is a gap, not a decision: when the
tool can record through the ScreenCast portal (a window or a screen picked by the compositor's own picker), the choice can come back.
A `capture.ini` that names it is read like any file with a key this tool does not have, and the key is dropped at the next write.

### The worker

`bingux-shell-client` (`shell/tools/client`), found by `BINGUX_SHELL_CLIENT`, else `<prefix>/libexec/bingux/bingux-shell-client`, else
`PATH`. Its commands are in its `main.rs`; what it says is one JSON object a line, and for a job that runs long the newest object is
also in a state file (a program started for the user has no stream the plugin can read before it ends).

| Command         | Does                                                                                                                                                                            |
| --------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `capabilities`  | connects and says whether a capture is possible (`ready`), whether windows can be captured, whether sound can be recorded, and why not                                          |
| `preview`       | the frozen pictures: every output, with and without the pointer, as fast PNGs in the runtime directory, before the selector opens                                               |
| `capture`       | the request as JSON on standard input: a screenshot (the frozen picture cropped, or a new one after the countdown), or a recording; saves, copies, plays the shutter, announces |
| `choose-folder` | the portal's FileChooser for a folder                                                                                                                                           |
| `notify`        | the notification of a saved capture and its buttons: Open, Copy, Save As… and Discard, as `capture-notify.py` had them; it stays ten minutes                                    |

A screenshot is a crop of the frozen picture when there is one, no countdown and the target is not a window (as the QML's
`frozen_screenshot`), else a new picture taken at least 180 ms after the selector left, so it is not in the picture. A region is cut as
the QML cut it (`region_crop`): its place on the output scaled to the picture's size, so an output at any scale is right. A recording
asks the compositor for a frame as the last one arrives and writes the newest one at each tick of the frame rate into
`gst-launch-1.0` (`fdsrc ! rawvideoparse ! videoconvert ! videoscale ! <encoder> ! h264parse ! mp4mux`), with the QML's encoders
(`vah264enc`, `nvh264enc`, `x264enc`, `openh264enc`, each tried on synthetic frames first), bitrate rule, `maxHeight`, audio branches
(`pulsesrc`, `avenc_aac`) and trim. A stop is `SIGTERM`: the worker ends the frames, closes the encoder's input and waits for the file.
A failure is a notification, "Capture failed" and the reason, as the QML's `notifyError` sent it.

Files go where the QML put them: the folder of the preferences, else `Screenshots` in the Pictures folder (from
`~/.config/user-dirs.dirs`) or `Recordings` in the Videos folder, named `Screenshot 2026-12-23 01-45-56-1a2b3c.png`, written under a
hidden name first and renamed when whole.

## What Gnoblin lacks, and what the tool does about it

| What                               | Evidence                                                                                                                                                                                                  | What the tool does                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| ---------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| A window that is not on top        | a window source is the window's rectangle of the composed output (`capture_shared.rs:1280`, `docs/guides/desktop-services.md:117`): a window over it shows in the overlap, a window under it is not there | as Gnoblin does it; the saved window is what is on the screen in its rectangle                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| The stacking order of windows      | the window nodes come in the order they opened; "the compositor's stacking is not in the tree" (`Tree::windows`), and `gnoblin::stdlib` offers the focus history only                                     | the hover pick walks the focus history (the one with the keyboard first), then the windows that never had it; with `raise-on-click` (the default) that is the stacking order for windows the user has clicked. A window with no identifier on the toplevel list yet stays in the walk, so it hides the windows under it, but it cannot be chosen (the pointer over it chooses nothing, Tab passes it over)                                                                                                                        |
| A program's output as a stream     | `gnoblin_core::process` has `Stream::{Inherit, Discard, Capture}` and `on_exit`: the output of a program comes whole when it ends, and nothing can be written to it afterwards (Gnoblin issue #904)       | the worker also writes its latest event to a state file, which a thread of the plugin (`follow.rs`) reads every 200 ms and posts to the plugin thread when it changed, so that poll does no file I/O on the plugin thread (what the plugin thread still does is listed under "Files" below); the hover time of a stop goes the other way in a `.stop` file. Only the latest event survives between two reads. When Gnoblin offers a line-by-line read and a write to a running program, the file, the thread and the stop file go |
| The Desktop portal capture backend | "Why not the portal"                                                                                                                                                                                      | not offered: the preference has no route behind it, so it is not a choice (a gap)                                                                                                                                                                                                                                                                                                                                                                                                                                                 |

### Rotated and flipped outputs

Not a gap. The frame says which `wl_output.transform` the compositor applied to the buffer (`ext-image-copy-capture-v1`,
`frame.transform`), and the worker undoes it for a screenshot (`Client::grab`) and for each frame of a recording (`record.rs`) with
`Frame::untransformed`, so both are the picture the output shows. It is tested as arithmetic on a numbered picture for the eight values. It
is not tried on a rotated output: Gnoblin sends `Normal` in every frame (`crates/protocols/ext-image-copy-capture-v1/src/lib.rs:391`), so on
Gnoblin the undo does nothing, and whether the buffer of a rotated output arrives upright is not established. A compositor that does report
a transform is covered.

### Files

What the plugin thread does with files, and what it does not:

- **Off the plugin thread:** the writes of `capture.ini` and the removal of pictures and state files (the `Chores` thread), the read of the
  state file of a running job (the follower thread), and the removal of old pictures when the plugin starts.
- **On the plugin thread:** the read of `capture.ini` when the plugin starts, the creation of the folder of pictures and the removal of the
  job's old state file when a preview or a capture starts, and the write of the `.stop` file when a stop carries a hover time (it has to be
  there before the signal that ends the recording).
- **Left alone on purpose:** a worker removes its own state, stop and temporary files when it ends. The plugin never deletes a state file of
  a worker it does not know has ended, so a recording that outlives a plugin reload keeps its files; it removes only pictures older than five
  minutes.
- **Measured** (the same system calls, 2000 runs each, on the shared build box while it was busy; a session was not running, so this is
  the cost of the calls and not of the plugin thread's turn):

    | Call                                       | Median | 99th percentile | Worst  |
    | ------------------------------------------ | ------ | --------------- | ------ |
    | create the folder of pictures, it existing | 4 µs   | 35 µs           | 132 ms |
    | remove a state file that is not there      | 1 µs   | 3 µs            | 3 ms   |
    | read `capture.ini` (400 bytes)             | 9 µs   | 64 µs           | 112 ms |
    | read the emoji recents                     | 9 µs   | 51 µs           | 28 ms  |
    | write the `.stop` file, on the disk        | 749 µs | 50 ms           | 218 ms |
    | write the `.stop` file, on a tmpfs         | 9 µs   | 68 µs           | 41 ms  |

    The runtime directory is a tmpfs, so the `.stop` write is microseconds there; it stays on the plugin thread because it must be on
    disk before the signal and a stop is one write. The worst cases are scheduling pauses of a loaded machine, not the calls. The first
    load of the emoji font and the emoji files at the plugin's start were not measured.

## Surface

| Surface                     | Band    | Where                                         | Size             | Keyboard | Input          |
| --------------------------- | ------- | --------------------------------------------- | ---------------- | -------- | -------------- |
| `bingux-capture` (selector) | overlay | a free card over each output                  | the output       | no       | the whole card |
| `bingux-capture-controls`   | overlay | a free card on the active output              | 320x176 to 360xH | yes      | the card       |
| `bingux-capture-close`      | overlay | a free card on the toolbar's top right corner | 32x32            | no       | the card       |

The selector is one free card of the host per output (the QML had a layer surface for each), and the toolbar and its close button are two
more, opened after it so that they stack above it. A free card is not closed by a click outside it and takes no grab and no Escape of the
host's, so the tool closes itself: Escape, the close button, the shortcut, another panel. The plugin has no surface of its own: it reads the
outputs from the compositor when it needs them (`bingux_shell_host::outputs`).

The QML's controls window held the toolbar and the close button that overhangs its corner in one input region. A free card is its own
region, so the close button is a card of its own, centred on the toolbar's top right corner and moved with it. It is the
toolbar's last Tab stop all the same (see "Keys" below): the host hands the keyboard from one card to the other.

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
(`CaptureTool.qml:1061-1089`, `src/layout.rs`). A press on its background starts the drag and the pointer is then given to the selector
under it (`Handle::grab_popup_pointer`): the selector's place on the output does not move, so the drag reads the pointer there. The
toolbar's own pointer events are in the card's coordinates, and the card is what moves: an event made before the compositor has moved
the card is read against its old place, and under load the card overshot the pointer (6 of 10 runs of the session test on a GPU renderer).

| Part             | Value                                                                                                                                                                                                                                       | QML                         |
| ---------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------- |
| Compact page     | 288 by 144 at (16, 16); a row of three target buttons, 80 high, 8 apart, each a control surface (12 px) with a 24 px icon over a 12 px name; the chosen one is on `hover`; Window is dimmed while the worker says it cannot capture windows | `:1159-1219`                |
| Mode pill        | 76 by 32, `elevated`, radius 16, two 35 by 26 buttons (the chosen one `text`, the other `hover` under the pointer), 16 px icons                                                                                                             | `:1225-1270`                |
| Shutter          | 48 px, a 2 px ring in `text`, a 34 px disc: `text` for a picture, `recordingIndicator` for a video; 0.85 under the pointer, 0.65 pressed; 40 % when it cannot be pressed                                                                    | `:1271-1299`                |
| Cursor, settings | 36 by 36, radius 8, 18 px icons, 4 apart at the row's right; the chosen one on `hover`                                                                                                                                                      | `:1300-1318`                |
| Close button     | 32 px circle on its own card, fill #242424 (#363636 hovered, #424242 pressed), 1 px outline, 18 px icon                                                                                                                                     | `:1135-1158`                |
| Settings page    | 360 wide, 16 px in, 12 px between its rows, a scroll view whose controls are 14 px short of the right so the scroll bar does not move them (`CaptureOptions.qml`)                                                                           | `CaptureOptions.qml`        |
| Page rows        | back button 36 and the title (14 px semibold); sound switches 56, pointer and clipboard switches 48; choices (a 12 px muted label over a 36 px rail); Save to 64; Advanced 48 with a chevron that turns 90°                                 | `CaptureOptions.qml:49-200` |

The settings page's height is the sum of its rows (`capture_settings_height`: 455 for a screenshot, about 518 for a recording, as the
spec has them), held to the output's height less 64.

## Motion

Every transition of the QML, what starts it, and what the port does. "Frames" says how each is held in a test that reads the frames the
compositor presented (`tests/desktop/session/test_capture_motion.py`, `bxdesktop/curves.py`), or the turns of the test compositor
(`shell/plugins/capture/tests/contract.rs`), or the stepped animation clock (`crates/ui/src/desktop/capture_motion_tests.rs`).

| What              | Property           | From       | To                | Duration | Curve    | Starts when                             | QML                                         | Port                                             | Frames                   |
| ----------------- | ------------------ | ---------- | ----------------- | -------- | -------- | --------------------------------------- | ------------------------------------------- | ------------------------------------------------ | ------------------------ |
| Marker, edge line | colour, opacity    | text       | accent            | 100 ms   | OutCubic | the pointer comes on or leaves a handle | `CaptureRegionMarker.qml:14-18`, `:926-931` | `use_tween_curve` in the marker, keyed by handle | session: marker colour   |
| Toolbar dim       | card opacity       | 1          | 0.25              | 100 ms   | OutCubic | a press is held on the region           | `:1065-1075`                                | a compositor-side timed write on both cards      | session: card opacity    |
| Page swap         | `settingsProgress` | 0          | 1                 | 160 ms   | OutCubic | the settings toggle, Escape, Back       | `:1090-1095`                                | `Tween` in `src/layout.rs`, stepped each frame   | contract: card and pages |
| Card growth       | size and place     | 320 by 176 | 360 by H          | 180 ms   | OutCubic | the same                                | `:1096-1107`                                | the same, on whole pixels (below)                | session and contract     |
| Settings height   | card height        | now        | the page's height | 180 ms   | OutCubic | a row appears or goes                   | `:1085-1088`                                | the same                                         | contract                 |
| Advanced chevron  | rotation           | 0          | 90                | 120 ms   | OutCubic | the Advanced row is pressed             | `ControlRow.qml:186-191`                    | `use_tween_curve`, `DeskMotion::Quick`           | ui: stepped clock        |

The chevron turned at once before: `OptionRow` rotated by the state, and the QML's row turns it over `Theme.motion`.

The card is placed by its edges: each edge is rounded to a whole pixel, and the size is the difference. The host rounds a card's size
and not its place, so a card at 795.13 with a size of 330 had its bottom edge at 1056.1 in one frame and 1055.6 in the next while it
grew with the bottom held (the bottom stays 24 px above the output's edge), and its outline and text were resampled between pixels.
Now the bottom edge is on one row and the middle on one column in every frame.

All are 0 under reduced motion and on a renderer with no `program` effects. The marker's are repainted by the face; the dim is a
compositor-side timed write on the two cards; the three numbers of the pages are the plugin's (`Tween` in `src/layout.rs`), which resizes
and moves the card once for each frame and gives the face the pages' progress: the card is a node of the host, so the plugin steps it, as
`ShellPopup`'s sizes were steps of the QML's `Behavior`. The page that is not shown is laid out where the output has it, so it does not ride the
card's moving edge (`:1160-1167,1329-1333`). Not animated in the QML either: the toolbar and the selector appear and go at once (the
`SurfaceFade` on the toolbar only follows the alpha for the blur), and the rows that Advanced shows come in with the card's growth.

## Tooltips

The mode buttons, the shutter, the cursor and settings toggles and the close button have the QML's tooltips (`ShellTooltip`): "Screenshot",
"Recording", "Take screenshot (Enter)" or "Preparing capture…" while the worker has not said it can capture, "Mouse cursor included" or
"hidden", "Capture settings" and "Cancel (Esc)". The bubble is `tooltip_bubble`, in a free card of its own that takes no pointer
(`src/tip.rs`): it comes after 500 ms of rest, at once when the pointer goes to another button while one is up, hangs 3 px over the button
(under it when there is no room), and fades out over 160 ms. The target buttons and the settings page's controls have none in the QML either.

## Keys

All keys of the toolbar's card go to the tool (`src/surface.rs`, `Core::key`) before the tree.

| Key            | Does                                                                                                                                                                                    |
| -------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Escape         | from the settings page back to the toolbar; from the toolbar close (not repeated)                                                                                                       |
| Return, Enter  | the shutter, when the settings page is not up and no press is held on the region (not repeated); silent while the shutter is off (the worker cannot capture, or a window is not chosen) |
| Tab, Shift+Tab | with the window target: the next and the previous window, wrapping, and the toolbar moves to the output the window is on; otherwise the tree's focus                                    |
| Arrows         | with the region target and no toolbar button holding the keyboard: the region moves 1 px, 10 with Shift, held inside the output                                                         |

The QML's arrows reach the region only while the toolbar's root item has the focus, which a click on a button or Tab to one takes away. The plugin
cannot ask the tree which button holds the focus, so it counts a Tab and a press inside the toolbar as taking it, and a press on the selector as giving it back.
A press on the toolbar's background (which drags it) counts too, where the QML's does not.

## Data

| What        | Where                                                                       | Notes                                                                                                                                |
| ----------- | --------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------ |
| Preferences | `$BINGUX_CAPTURE_SETTINGS_PATH`, else `$XDG_CONFIG_HOME/bingux/capture.ini` | `[capture]`, the twelve keys of the QML's thirteen that this tool has (not `backend`), other sections left alone, written atomically |

## Exports and events

`capture::open`, `capture::open_options`, `capture::close`, `capture::status` (JSON), `capture::options` (JSON of the preferences),
`capture::configure` (a JSON object of preferences and a `region`, each of exactly the type of its key as `CaptureOptions.validate` had it, a whole-number region; checked whole, then applied; the answer is the status or `{"error"}`),
`capture::show` (a kind and a target, an empty one left out, then open), `capture::stop` (finishes a recording, cancels a countdown; the time the pointer came
onto the stop control, in ms, lets the worker cut the end the stop made), `bingux.capture.take` (a capture was asked for; never while
`ready` is false), `bingux.capture.state` (the capture's phase changed: the status as JSON, which is how the bar learns of a countdown, a
recording and its start time) and `bingux.panel.opened` / `closed` with `"capture"`. Another panel opening closes the tool, as
`closePanelsExcept` did, and the tool opening closes the other panels (`tests/desktop/session/test_panel_exclusive.py`). The selector
shows the picture it froze before it opened, so a panel that was up then is still in that picture, though it is closed: the session
test reads whether it is closed from the plugin's status, not from the screen.

While a capture is under way (a countdown, a start, a recording, its writing out), `capture::open`, `open_options`, `show` and `configure`
change nothing and answer `{"error"}`: "A capture is already in progress" (`open`, `show`), "Cannot change options during capture"
(`configure`, `open_options`); `show` and `configure` also answer "Window capture is unavailable" for the window target on a recorder that
cannot capture windows, and `show` "Unknown capture mode" or "Unknown capture target". A selector never opens over a recording, so the bar's
Stop control stays and the running worker is never left without its handle.

The status adds what the worker said: `countdown`, `started` (seconds since the epoch), `recording` (the target), `recordingRegion`,
`saved` (the file, or a partial recording after an error), `result` (the line the QML showed: "Screenshot saved · Copied to
clipboard") and `picture` (whether the selector shows a frozen picture).

The portal backend's screenshot requests (`services/portal`, through `binguxctl capture request`) are the QML's four functions as exports, with
the answers the QML printed, as JSON text:

| Export                            | Answer                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| --------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `capture::request_interactive ID` | `{"ok":true}` and the selector opens as a screenshot of a region or a screen: while the request runs the tool shows a screenshot and a region for a window target, the toolbar's mode and window buttons are off, and the preferences (and `capture.ini`) are never changed by the request; or `{"ok":false,"error"}`: "Invalid request ID" (1 to 64 of letters, digits, `.`, `_`, `-`), "Request ID already used", "A capture is already in progress" |
| `capture::request_desktop ID`     | the same answers; no selector, every output as one picture, as `grim` makes it                                                                                                                                                                                                                                                                                                                                                                         |
| `capture::request_result ID`      | `{"id","state":"pending\|saved\|cancelled\|error\|unknown","path","message"}`; finished requests are kept ten minutes, fifteen at most                                                                                                                                                                                                                                                                                                                 |
| `capture::request_cancel ID`      | `{"ok":true}` (a running capture is stopped, a selector is closed) or `{"ok":false,"error":"Request is not pending"}`                                                                                                                                                                                                                                                                                                                                  |
| `capture::take`                   | the shutter of an open, ready selector: `{"ok":true}`, or an error line as the QML's `take` had it                                                                                                                                                                                                                                                                                                                                                     |

A request saves a private PNG in the temporary folder (`bingux-screenshot-XXXXXX.png`, as Gnoblin's portal screenshots do); it never copies to the
clipboard, sends a notification, plays the shutter or notifies a failure.

## Open and close

The shortcut asks the worker for the frozen pictures first (`preview`), and only when they are on disk does the selector open over them:
a shell surface that dismisses itself when a panel opens does it after the pixels are frozen, as the QML's `opening()` did. The state is
`preparing` meanwhile, and the shortcut cancels it. When the worker cannot take them the selector opens over the live desktop with
"Live preview · " and the reason at the top, as the QML does when its picture cannot be frozen. A frozen picture is a PNG in
`$XDG_RUNTIME_DIR/bingux-capture`, which only the user can open; it goes when the selector closes, or when the capture that was given it
ends. When the plugin starts it removes the pictures older than five minutes that an earlier run left; a worker removes its own state
files when it ends.

The QML's `Image` read the file before its window was shown, so the picture was on the first frame. The cards here read it on a worker,
so they are made invisible (opacity 0) and shown together, in one write, when every card with a picture reports that its tree is built
and its picture has landed (`EmbedRoot::is_whole`). A picture that has not landed 750 ms after the first card was ticked is not waited
for. A selector with no frozen picture is not held.

## Since the first version

- The recording guide is shown: while a region is recorded `open_guides` puts a thin shade over every output that leaves the bar
  clear, with an outline and the markers round the region (`RecordingRegion.qml`; `surface.rs`, `open_guides` and `close_guides`). The
  first version of this page said nothing showed it.
- Every button of the toolbar and the close button is a Tab stop with the focus ring and Space to press, as the QML's
  `activeFocusOnTab` buttons are (`ActionButton.qml:23`); the toolbar's buttons were not focusable before, so Tab never moved.
- The close button is the toolbar's last Tab stop, as in the QML: when Tab (or Shift+Tab) wraps the toolbar's focus round, the tree
  says so (`EmbedRoot::take_focus_left`, from Freya's focus move) and the plugin moves the keyboard to the close card with
  `Handle::focus_popup`; Tab on the card, which wraps its one button, gives it back. The tool's own keys act whichever button has the keyboard, as the QML's application shortcuts do: the card hands Escape (back from the settings page, else close), Return (take) and the arrows (nudge the region) to the toolbar's handler.
- The bar's recording indicator (the countdown, "Starting…", the time, "Saving…" and the stop) is the top bar's: it follows `bingux.capture.state` and a press on it
  calls `capture::stop` (`shell/plugins/top-bar/src/recording.rs`). While the pointer rests on the indicator of a recording the worker can cut
  (`cleanStop` in the status), the bar keeps the time it came and the recording's elapsed text, says "Stop at M:SS · Trim this hover and click"
  in the tooltip, and passes the time to `capture::stop`, which leaves it in `NAME.stop` for the worker's trim.
- Several outputs at different, fractional scales: each output's overlay and the toolbar's card are made at that output's scale
  (`output.scale`, `surface.rs`); `tests/desktop/session/test_fractional_outputs.py` draws two outputs at 1.25 and 1.5 and checks each surface's buffer scale against its output.
- What "What Gnoblin lacks" lists.

## Tests

- `src/region.rs`, `src/options.rs`, `src/state.rs`, `src/tool.rs`, `src/layout.rs`, `src/store.rs`: the geometry, the preferences and their file,
  the phases, the session of the selector (draw, move, resize, handle hover, windows, the keys) and the toolbar's places and tweens.
- `crates/ui/src/desktop/tests.rs`: the components at 1x and 2x in both schemes and the flat palette (shades, border, markers, label,
  highlight, the guide, the toolbar's boxes and the settings page's rows).
- `tests/contract.rs`: the cards against Gnoblin's test compositor: the selector over each output, the toolbar and its close button, the
  page swap and the card's growth, Escape, the keys, a drag of the toolbar and of the region, the exports.
- `tests/desktop/session/test_capture_motion.py`: the page swap, the dim and the marker read from every presented frame (the
  curve, the length, the bottom edge held) on `--renderer gles`, and reduced motion in one frame; on `--renderer software`, the flat look,
  the pages swap in one frame and the curves are skipped; `shell/plugins/capture/tests/contract.rs`: the card, its
  picture, the tool's idea of it and the close button every 16 ms turn; `crates/ui/src/desktop/capture_motion_tests.rs`: the chevron.
- `shell/tools/client`: the request and its limits, the crop of a region at any scale, the PNG and JPEG files, the video size and bitrate, the
  pipeline, the file names and folders, the state file, the portal's file URIs, and the notification's buttons.
- `tests/desktop/session/test_capture.py`: the plugin loaded by a headless Gnoblin with real input and screenshots, with the real worker:
  a region, a screen, a window and a JPEG screenshot, each saved file compared to the byte with the session's own screenshot; the clipboard
  read back; the notification read off the session bus; the frozen picture held while the desktop changes under the selector; a recording
  stopped by the shortcut, its MP4 read back; a failure.
- `tests/desktop/session/test_capture_indicator.py`: the top bar and the capture plugin in one session: a recording shows in the bar, its time counts up, a press
  on the indicator stops it and saves the file.
