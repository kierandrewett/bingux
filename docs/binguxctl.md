# binguxctl

`binguxctl` controls the running Bingux shell. The shell is a set of Gnoblin plugins, so `binguxctl` calls what the plugins
export (`gnoblinctl plugin call NAME ARG...`), asks the compositor about windows (`gnoblinctl window`), and reads and sets
audio and media through the session's own sound server and media players. It does not start another shell or restart the
compositor. `--help` lists commands; each command also has its own help.

[Plugin session commands](../design/shell.md#binguxctl-on-the-plugin-session) lists, for every command, the export it calls and
the commands that wait for an export a plugin does not have yet.

```sh
binguxctl capture                         # Open the capture selector
binguxctl capture open --mode screenshot --target region
binguxctl capture open --mode recording --target screen
binguxctl capture stop                    # Finish the current recording
binguxctl capture status                  # JSON, including savedPath and elapsed time
binguxctl capture request photo-1 --interactive   # Choose a region; prints JSON
binguxctl capture request photo-2 --desktop       # Capture every output; prints JSON
binguxctl capture result photo-1                  # JSON: pending, saved, cancelled, error or unknown
binguxctl capture cancel-request photo-1          # Cancel a pending request
binguxctl search query "firefox"
binguxctl controls open
binguxctl calendar toggle
binguxctl notifications open
binguxctl dnd on
binguxctl sidebar select notes
binguxctl sidebar open
binguxctl sidebar edge right
binguxctl emoji open
binguxctl ipc introduction show          # Open the first-login introduction
binguxctl identify show DP-1 HDMI-1      # Label DP-1 as 1 and HDMI-1 as 2
binguxctl identify hide                  # Remove display labels now
binguxctl status
binguxctl reload
```

`identify show CONNECTOR...` labels the named displays in the order given: the first connector is shown as 1, the second as 2, and so on. The labels last five seconds and replace any earlier labels. `identify hide` removes them immediately. Connector names are the Output values on the Displays page, such as `DP-1`. See [desktop shell](desktop-shell.md#display-identification) for the behaviour when outputs change.

`capture toggle` retains the keyboard shortcut's behaviour: open or close the selector, cancel a countdown, or stop a recording.
`--mode` and `--target` apply only to `capture open`; omitted options retain the UI preferences. Capturing and setting
Do Not Disturb are asynchronous; their status commands report the resulting state.

`capture request ID --interactive` opens the region selector for a request and `capture request ID --desktop` captures every output without a picker. Both print `{"ok":true}` or `{"ok":false,"error":"..."}` at once. `capture result ID` prints `{"id":"ID","state":"pending|saved|cancelled|error|unknown","path":"...","message":"..."}`; `unknown` means no such request. `capture cancel-request ID` cancels a pending request. IDs are 1 to 64 letters, digits, dots, underscores or dashes. Only one capture runs at a time. Requests never copy to the clipboard or send a notification. A request made while the target preference is window fails, because requests capture regions or screens only.

Search, calendar, controls, metrics, keyboard and notifications accept `open`,
`close`, `toggle` and `status`. `open`, `close` and `toggle` print `{"ok":true,"open":BOOL}`, the state asked for; `status`
prints `{"open":BOOL}`. `sidebar` also supports `popout`, `dock`, `select` and `edge`; the plugin has no pop-out window, so
those two say so and fail. `dnd` accepts `on`, `off`, `toggle` and `status`.

`status` prints one JSON object with a key for every panel (`search`, `calendar`, `controls`, `metrics`, `keyboard`,
`notifications`, `sidebar`, `capture`) and `doNotDisturb`. A key is `null` when the plugin that owns the panel is not running.

`binguxctl list` prints the name of every function the session's plugins export. To call one that has no named command:

```sh
binguxctl ipc TARGET METHOD ARGUMENT...   # calls the export TARGET::METHOD
```

Arguments are passed directly, without shell evaluation, and typed as `gnoblinctl plugin call` types a bare value (`0.5` is a
number, `true` a boolean). Read commands print JSON. Failures print a diagnostic to stderr and return nonzero. A command that
may already have run is never repeated.

`binguxctl` finds `gnoblinctl` on `PATH`; `BINGUX_GNOBLINCTL` or `--gnoblinctl` names another. Gnoblin's own `GNOBLIN_IPC_SOCKET`
and `XDG_RUNTIME_DIR` choose the session.

Screenshots play GNOME's `screen-capture` sound event after a successful save.
The sound follows the current sound theme and event-sound setting. Cancelled or
failed captures, previews, and recordings do not play the shutter.

## Audio and media

```sh
binguxctl audio status
binguxctl audio volume 40
binguxctl audio up 5
binguxctl audio toggle
binguxctl audio mute --input
binguxctl media list
binguxctl media toggle
binguxctl media next --player org.mpris.MediaPlayer2.spotify
binguxctl media seek 30 --player org.mpris.MediaPlayer2.spotify
```

Audio values are percentages, limited to 0-100. `up` and `down` default to five
percentage points. Volume changes retain the current mute state; use `unmute`
explicitly. `--input` selects the default microphone instead of the output.
Unavailable devices return an error. Audio goes through `wpctl` and `pw-dump`, the sound server's own tools.

Media commands use the player that is playing (the first player when none is), or an exact D-Bus ID
from `media list` when `--player` is supplied, over the session bus. Available actions are `play`,
`pause`, `toggle`, `next`, `previous` and `seek`. Seek takes an absolute position
in seconds. Unsupported actions and missing player IDs return errors.

The Bingux Gnoblin module binds the play/pause, next and previous media keys
(including keys sent by devices such as Solaar) to `binguxctl media toggle`,
`next` and `previous`.

## Notifications, dock and windows

```sh
binguxctl notifications list
binguxctl notifications invoke ID ACTION_ID
binguxctl notifications dismiss ID
binguxctl notifications clear
binguxctl dock list
binguxctl dock pin APP_ID
binguxctl dock move APP_ID 2
binguxctl dock launch APP_ID
binguxctl windows list
binguxctl windows minimize WINDOW_ID
binguxctl windows activate WINDOW_ID
binguxctl windows close WINDOW_ID
```

Use the exact IDs returned by the list commands. A notification's ID is the number `notifications list` prints; its lists
include available action IDs. `clear` dismisses all notifications.

Dock actions operate on listed tiles and use the same pin, reorder and launch operations as the dock's menu and pointer.
`launch` requests a new window; `activate` restores an existing window or launches a pinned app. `unpin` removes a pin.
Positions are zero-based; moves across pinned/running sections require changing the pin state first.

Window IDs are the compositor's, the ones `gnoblinctl window list` prints. `windows list` reads the dock's view of them,
which includes whether a window is minimised; without the dock it reads the compositor's list and `minimized` is `null`.
`activate` also restores a minimised window; `restore` only removes minimisation.

`windows menu WINDOW_ID X Y` opens the window menu of that window, the ID being the one `windows list` prints, at the global point
(X, Y). The dock has to run: the menu takes the compositor's own id of the window, which the dock lists, and the command finds it by
the window's app ID and title. It prints `{"ok":true}`, or `{"ok":false,"error":TEXT}` when the window or the screen is gone.
`binguxctl ipc shell windowMenu PAYLOAD` takes the JSON request itself (`menu_type` `wm`, `window_id` as text and in the compositor's
own id, `x`, `y`; `menu_type` `app` opens none). `binguxctl ipc shell layoutSnapshot` prints the layout the session runs with, the
snapshot that is written to `bingux.toml` once at the first start.

## Capture settings

```sh
binguxctl capture options
binguxctl capture configure --no-copy --cursor --delay 3
binguxctl capture open --mode recording --fps 30 --max-height 1080 --audio system
binguxctl capture open --region 100 100 800 600 --output ~/Pictures/Screenshots
```

`configure` saves options without opening the selector. `open` can apply options
and open it in one command. Supported settings include mode, target, frame rate,
height limit, delay, quality, audio source, image format, encoder,
output directory, cursor visibility, clipboard copying and region. Use
`--no-cursor` or `--no-copy` to turn those options off. `--help` lists valid values.

Regions use logical coordinates relative to the selected capture screen. A
region must fit the screen. Each request is validated in full before any
preference changes, and options cannot change during an active capture.

## Devices and desktop settings

```sh
binguxctl controls page network
binguxctl controls page audio --input
binguxctl audio devices
binguxctl audio devices --input
binguxctl audio select DEVICE_ID
binguxctl network list
binguxctl network connect CONNECTION_UUID
binguxctl bluetooth list
binguxctl bluetooth scan on
binguxctl power set balanced
binguxctl night-light on
binguxctl awake on
```

Control-centre pages are `network`, `bluetooth`, `audio`, `display`, `vpn`,
`power` and `customise`. Opening a page is idempotent. `--input` opens the
microphone tab on the audio page. Audio device IDs are PipeWire node names
from `audio devices`; pass `--input` to select a microphone.

`audio devices` and `audio select` work now. `network`, `bluetooth`, `vpn`, `power`, `night-light`, `awake`, `controls list`,
`show` and `hide` have no plugin form
yet: each fails and names the export that would carry it (see the table in the design page). The commands keep the arguments
they always had, and the values they check before calling anything (a Bluetooth address, a connection UUID, a power profile).
`privacy status` prints what the bar knows of the microphone and camera.

## Applications, keyboard sources and control visibility

```sh
binguxctl apps list
binguxctl apps list "Text Editor"
binguxctl apps launch org.gnome.Nautilus
binguxctl apps launch org.gnome.Nautilus --new-window
```

```sh
binguxctl keyboard list
binguxctl keyboard select xkb de
binguxctl keyboard next
binguxctl keyboard previous
```

The keyboard commands go through the top bar's `top-bar::keyboard` and `top-bar::keyboard-select` exports, so the bar must be
running. `keyboard list` prints `{"ready":BOOL,"busy":false,"error":null,"sources":[{"type","id","name","selected"}]}` (`ready` is
whether the seat tells its layouts; `busy` and `error` are fixed, because a choice is sent and not awaited). `keyboard select TYPE ID`
takes a type and an ID from the list, and `next` and `previous` move one layout from the one in use, wrapping at the ends. All three
print `{"ok":true,"pending":true}` once the seat has been asked, and the change shows in the next `keyboard list`. A layout the
list lacks fails with `Keyboard source not found; use keyboard list`, and a seat that lists none with `Keyboard controls are
unavailable or busy`.

`apps list` returns installed applications in name order. Its optional search
text matches app IDs, names and generic names, without case sensitivity. The list is what a menu shows: applications that are
hidden, `NoDisplay`, not for this desktop, or whose `TryExec` program is missing are left out.
`apps launch` requires an exact listed ID; the `.desktop` suffix is optional.
It uses the dock's launch feedback and works for apps outside the dock.
`--new-window` requests the app's `new-window` desktop action when one exists,
otherwise it performs a normal launch. The app decides whether that creates
another window. A pending response confirms dispatch, not a successfully
opened window. The dock plugin does the launching, so the dock must be running.

## Settings

```sh
binguxctl settings                        # Open the first settings page
binguxctl settings appearance
binguxctl settings desktop
binguxctl settings search
```

`settings [PANEL]` launches `bingux-settings PANEL` detached and returns
immediately. Panels are `appearance`, `background`, `desktop`, `search`,
`display`, `sound`, `network`, `bluetooth`, `power`, `keyboard`, `mouse`,
`datetime`, `users` and `about`. An unknown or omitted panel opens the first
page. Set `BINGUX_SETTINGS_BIN` to run a development build instead of the
installed `bingux-settings` executable.
