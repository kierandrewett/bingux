# Capture

Bingux Capture is the Gnoblin plugin `capture` (`shell/plugins/capture`, block `bingux-capture` in
`config.kdl`). A program it starts, `bingux-shell-client`, takes the pictures and writes the files.
From a terminal or script, call the plugin's functions with `gnoblinctl plugin call`: `capture::open`,
`capture::close`, `capture::stop`, `capture::status`, `capture::options`, `capture::configure` and
`capture::show`. `binguxctl capture` still speaks Quickshell IPC, like the rest of `binguxctl`, and does
not reach the plugin until `binguxctl` moves to the plugins' functions. See
[the capture surface](../design/surfaces/capture.md) for each function.

Alt+S opens Bingux Capture. Press it again to close the selector, cancel a pending
capture, or stop and save a recording. The top-bar Stop button also ends a recording.

Enter captures. Escape returns from settings to the capture controls. Press Escape
again to close the selector, even when a button has focus. Holding Escape does not
dismiss both pages at once.

Drag to draw a region. Drag inside it to move it, or drag an edge or corner to resize
it. Arrow keys move the region; Shift moves it ten pixels at a time. Reopening the
selector remembers the last region.

Drag the compact toolbar by its background to move it. It fades in over 120 ms and
dims to 25% while you draw, move, or resize a region. It returns to full opacity on
release. Reduced-motion mode skips these fades.

## Select and capture

Settings open inside the same card. The page transition takes 160 ms and the card
resizes over 180 ms. Controls fade between pages. Reduced-motion mode skips the
transition.

Recording settings provide separate System audio and Microphone switches. Both
default to off. Microphone capture uses the default input device. The frame rate, the height limit and the encoder
choices of a recording are under Advanced; a screenshot has no Advanced row.

Screenshot settings hide video options. Image quality appears only for JPEG. Save to
opens a folder chooser; Reset restores the default output folder.

## Preview and capture targets

When Alt+S is pressed, `bingux-shell-client` takes a full-resolution picture of every output
with and without the OS cursor, over the compositor's `ext-image-copy-capture-v1`, and the selector
opens over those pictures. The cursor toggle switches between the two for the saved file.

The selector dismisses open menus only after the frozen frame arrives. A zero-delay
region or screen screenshot is cut from that same picture, so the saved pixels are the ones
on the screen when the shortcut was pressed. Recordings, window screenshots and delayed screenshots
capture the live desktop after the selector closes.

If the picture cannot be taken, the selector opens over the live desktop and says why at the top
("Live preview" and the reason).

Region, window and screen modes are available for screenshots and recordings.
Window mode chooses the window under the pointer on the selector (Tab walks through the
windows) and captures that window's rectangle of the screen, as Gnoblin gives it: a window
over it shows in the overlap. Screen selection is per monitor. A rotated or flipped output is captured as the
screen shows it: the worker undoes the transform the compositor reports for the frame.

While recording a region, a guide with its white outline and rounded markers is not yet drawn
(see the capture surface page, "Not done").

Hovering the top-bar Stop button marks the intended ending. Clicking it trims the
hover and click tail. Moving the pointer away cancels the mark. If trimming fails,
Bingux preserves the original recording and reports its path.

## Capture settings

Capture options persist in `$XDG_CONFIG_HOME/bingux/capture.ini`, normally
`~/.config/bingux/capture.ini`. Defaults and choices are:

| Option          | Accepted values                        | Default                       |
| --------------- | -------------------------------------- | ----------------------------- |
| Mode            | Screenshot, recording                  | Screenshot                    |
| Target          | Region, screen, window                 | Region                        |
| Cursor          | On, off                                | Off                           |
| Copy screenshot | On, off                                | On                            |
| Delay           | 0, 1, 2, 3, 5, or 10 seconds           | 0 seconds                     |
| Image format    | PNG, JPEG                              | PNG                           |
| JPEG quality    | Compact, balanced, high                | Balanced                      |
| Frame rate      | 15, 30, 60 fps                         | 30 fps                        |
| Maximum height  | Original (0), 720, 1080, 1440, 2160 px | 1080 px                       |
| Audio           | None, system, microphone, both         | None                          |
| Encoder         | Automatic, CPU                         | Automatic                     |
| Backend         | Automatic, portal                      | Automatic                     |
| Output folder   | Absolute path                          | XDG Pictures or Videos folder |

The cursor option includes the OS pointer in the screenshot. Copy screenshot controls
whether the saved PNG or JPEG is placed on the clipboard. Turn it off in Screenshot
settings or run `gnoblinctl plugin call capture::configure '{"copy": false}'`.

System audio records the desktop output, Microphone records the default input, and
Both records both sources. Automatic encoding tries a supported hardware encoder
before falling back to CPU encoding. The QML's Desktop portal backend choice is not offered: it had no route behind it.

Return and keypad Enter activate Capture after a toolbar control takes focus.
While settings are open, Enter remains available to settings controls.

## Saved captures

Saved recordings use desktop notifications with Open, Save As, and Discard actions.
Errors use the same notification path and include the location of any preserved
partial recording.

Saved screenshots send a notification with an image preview and Copy, Save As, and
Discard actions. Copy publishes the final PNG or JPEG through the Wayland clipboard.
The clipboard owner stays alive for later paste requests.

Click the notification body to open the image. Save As opens the desktop file chooser
and keeps the original. Discard moves the original to Trash. Actions target the
capture's saved path and refuse to modify a file changed after capture.

## Recording quality

Recordings use H.264 in an MP4 container. The defaults are balanced quality, 30 fps,
and a 1080-pixel height limit. Bingux does not upscale video. Choose 720p or 15 fps
to reduce the workload on a slower machine.

Automatic encoding tests hardware support before use and falls back to x264 or
OpenH264 on the CPU. CPU mode skips the hardware check. A GPU is not required. If a
device fails during recording, Bingux reports the error and preserves the original.

## Capture backend

Pictures and video frames come from the compositor over `ext-image-copy-capture-v1`, with
windows named through `ext-foreign-toplevel-list-v1`. Screenshots are encoded by
`bingux-shell-client` itself (PNG, JPEG). Recordings go through GStreamer's `gst-launch-1.0`
(`rawvideoparse`, `x264enc` or a hardware encoder, `mp4mux`; `pulsesrc` and `avenc_aac` for sound).
`ffmpeg` is optional, for cutting the end that a stop made. The clipboard is owned by
`bingux-image-clipboard` over `ext-data-control-v1`. The ScreenCast portal is not used: Gnoblin
asks before every share when the caller has no application ID.

Frozen previews and the state files of running captures are in `$XDG_RUNTIME_DIR/bingux-capture`, a folder only the user can open.
Without `XDG_RUNTIME_DIR` there is no such folder, and the tool says so instead of keeping pictures of the desktop elsewhere.
Bingux removes the pictures when the selector closes and when the capture ends. When the plugin starts (or is reloaded) it removes
the pictures older than five minutes that earlier runs left. A worker removes its own state files when it ends, so the files of a
recording that is still running stay until it ends, whatever reloads happen meanwhile.

Video is encoded by the worker into a hidden temporary file in the destination folder and renamed
after the muxer finishes, so a half-written recording never has its final name. Non-empty failed
recordings are preserved for recovery.

## Portal requests

The Bingux portal backend's screenshots (`services/portal`) ask the plugin through `capture::request_interactive`, `request_desktop`,
`request_result` and `request_cancel` (`gnoblinctl plugin call`). A request has a caller-chosen ID. An interactive request opens the normal
region selector with the screenshot mode; a desktop request captures every output with no picker. The request state is kept for ten minutes,
with at most fifteen finished requests; an ID cannot be reused while its entry is kept.

Requests save a private PNG in the temporary directory, as Gnoblin's portal screenshots do. The result path names that file. Requests never
copy to the clipboard, send a notification, or play the shutter. Only one capture runs at a time, so a second request fails at once. A saved
window target does not open the window picker for a request: the request uses the region selector instead. `binguxctl capture request` still
speaks Quickshell IPC until `binguxctl` moves to these functions.

## Shortcuts

Alt+S is bound by the plugin through Gnoblin (`seat.bind`). Pressing it opens the selector, closes it,
cancels a pending capture, or stops and saves a recording. Remove any duplicate capture command from
Gnoblin's `shortcuts` configuration. The plugin's block is

```kdl
bingux-capture {
    path "/usr/lib/bingux/plugins/libbingux_shell_capture.so"
    prefix "/usr"
}
```

`prefix` is where `libexec/bingux/bingux-shell-client` and `bingux-image-clipboard` are installed. For
development, `BINGUX_SHELL_CLIENT` and `BINGUX_IMAGE_CLIPBOARD` name the programs.

## Verify capture

```sh
# The worker and the plugin: unit and contract tests (on a box with Gnoblin installed)
GNOBLIN_PREFIX=/opt/gnoblin cargo test --manifest-path shell/Cargo.toml -p bingux-shell-client -p bingux-shell-capture
# A real session: real input, real captures compared with the session's own screenshot
BINGUX_SHELL_TESTS="session/test_capture.py" GNOBLIN_PREFIX=/opt/gnoblin tests/desktop/shell-session.sh --renderer software
```

The session test takes a region, a screen, a window and a JPEG screenshot and compares the saved
pixels, byte for byte, with `grim`'s picture of the same screen; reads the clipboard back; reads the
notification off the session bus; records for a few seconds and decodes the MP4.

Portal window selection, mixed-DPI and fractional scales, and other compositors need interactive
platform coverage. Pure tests cover HiDPI crop arithmetic.

## Compositor support

Successful screenshots play the GNOME `screen-capture` shutter event through
libcanberra. The current sound theme and event-sound preference apply. Preview,
cancellation, failure and recording completion do not play the shutter.

The selector is one card over each output (`bingux-capture`); the toolbar and its close button are two more
cards above it. The toolbar's blur is the host's (`look.blur`).
