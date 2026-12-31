# Bingux desktop-shell contract

## Surface animation ownership

Bingux animates the contents and visibility of its own layer-shell surfaces.
The Gnoblin drop-in therefore sets `animation = "none"` for Bingux layer
namespaces, preventing a second compositor transition. Gnoblin's shared
animation system supports layer-shell events and `gnoblinctl` previews; to
opt in a specific panel, narrow or remove its `none` rule and attach a
registered `layer-open` / `layer-close` animation. Keep the default exclusion
for surfaces whose motion is already handled by Bingux.

Use `gnoblinctl animation surfaces` to list live layer IDs and namespaces, then
preview an opted-in transition with `gnoblinctl animation preview NAME
--namespace NAMESPACE`.

## Scope

The Bingux desktop shell is an optional profile feature. It supplies the top bar,
dock, search surface, notification surface, and on-screen display for a Gnoblin
session. The top bar includes a clock, tray, metrics, privacy, input, network,
audio, and power indicators. Run `bingux-config set desktop.clock_seconds true`
to show seconds; the clock then redraws
every second. Bingux is not a compositor and does not modify GNOME Shell UI.
The wallpaper and the desktop menu are the `wallpaper` Gnoblin plugin ([Wallpaper](#wallpaper)). The Control Centre is the
`control-centre` Gnoblin plugin ([Control Centre](#control-centre-plugin)). Alt+Tab is the `switcher`
plugin ([Window switcher](#window-switcher)), and the window menu, the Not Responding dialog, the display labels and the
first-login card are the `window-tools` plugin ([Window tools](#window-tools)). The titlebars of windows the compositor frames are the
`bingux-window-frames` plugin ([Window frames](#window-frames)). Panels and the dock keep their own pointer menus.

The tray uses `QsMenuAnchor` for left and right menu actions. Pixmap-only tray items, including the disconnected Tailscale item in the validation VM, use a visible local glyph fallback when the layer-shell icon provider cannot render the image URL.
The reference implementation uses Quickshell 0.2.1 for layer-shell surfaces. Quickshell supplies `zwlr_layer_shell_v1`, `zwlr_foreign_toplevel_manager_v1`, StatusNotifierItem menus, desktop-entry actions, and the desktop-notification service used by this shell. Bingux pins the exact Quickshell package through its flake lock.

Quickshell is pre-1.0. Bingux source must target the pinned 0.2.1 release line. A Quickshell update is a deliberate compatibility change, not an automatic API promise.

## Process model

```text
Gnoblin config.kdl shortcut
          |
          v
binguxctl -> gnoblinctl plugin call -> search plugin
                                          |
                                   search-v1.sock
                                          |
                                   bingux-searchd
```

Search, emoji, capture and the window switcher receive shortcuts over persistent compositor connections. Bare Super toggles search on release without another key or pointer action. Keep duplicate command bindings out of `config.kdl`. `bingux-statusd` publishes system metrics and the lock screen's volume card through its local sockets, and starts the lock client when the session object asks for a lock; what it takes from Gnoblin is in the table of `services/statusd/README.md`. The QML process does not parse compositor messages or start long-lived daemon monitors. It connects to local Unix sockets and renders typed records from the daemons. `SystemIndicators` also runs a bounded `nmcli` probe to identify the current NetworkManager connection type; the probe is killed after two seconds and is retried every five seconds.

The shell and daemon run as the profile user. The socket directory has mode `0700`. The socket has mode `0600`. The service does not listen on TCP or another network transport.

The daemon reads nothing from a compositor socket: it reads the outputs and watches the session's signals through `gnoblinctl`. The lock watcher retries with bounded backoff while the compositor is unreachable; a feedback record whose outputs cannot be read is dropped with a log line. The daemon must not emulate the Super key or subscribe to the development-only Mutter key signal.

## Metrics socket protocol v1

`bingux-statusd` samples `/proc/stat`, `/proc/meminfo`, and `/proc/net/dev` once per second. It publishes
newline-delimited UTF-8 JSON records at `$XDG_RUNTIME_DIR/bingux/metrics-v1.sock`.

An optional `extra` object adds `cpuTemperatureCelsius`, `load1`, `load5`, `load15`,
`logicalCpus`, `swapUsedBytes`, `swapTotalBytes`, `diskReadBytesPerSecond` and
`diskWriteBytesPerSecond`. Missing sensors and first-sample disk rates are null.
CPU temperature uses recognised CPU hwmon drivers; generic board, GPU and NVMe
sensors are excluded. Disk rates count whole physical devices, omit partitions
and virtual devices, and ignore new devices or reset counters until a baseline
exists. See the kernel's [disk statistics](https://docs.kernel.org/admin-guide/iostats.html)
and [hwmon interfaces](https://docs.kernel.org/hwmon/sysfs-interface.html).

The service sends the most recent record when a client connects. It then sends one record after each sample. The
first record after service start has `null` CPU and network rates because there is no previous sample. The socket
directory has mode `0700`, and the socket has mode `0600`.

```json
{
    "protocolVersion": 1,
    "type": "metrics",
    "cpuPercent": 17.25,
    "memoryTotalBytes": 67331813376,
    "memoryUsedBytes": 34184560640,
    "networkReceiveBytesPerSecond": 306151.62,
    "networkTransmitBytesPerSecond": 62684.49
}
```

`cpuPercent`, `networkReceiveBytesPerSecond`, and `networkTransmitBytesPerSecond` can be `null`. The QML client
must retain a received sample for no more than three seconds. It must then show the metric as unavailable while it
reconnects with bounded backoff. A metrics failure must not stop the top bar, tray, or search interface.

The record has no field that comes from the compositor. Earlier daemons added `desktopStateAvailable`, `inputSources`, `currentInputSource` and the privacy fields (`privacyAvailable`, `screenSharing*`, `microphone*`, `locationInUse`) from Gnoblin 0.1's control socket; Gnoblin 0.2 has no such socket, and a plugin reads the same state from Gnoblin's services (`services/statusd/README.md`, "What the daemon takes from Gnoblin"). A client treats a record that omits them as one with no desktop state.

## OSD socket protocol v2

`bingux-statusd` publishes newline-delimited UTF-8 JSON records to `$XDG_RUNTIME_DIR/bingux/osd-v2.sock` for the lock
screen's volume card. Gnoblin raises no OSD event for volume or microphone changes: its default key bindings run `wpctl` and
nothing else, so the daemon follows the default output and input itself with `pactl subscribe`, and sends a record when the
level or mute state of the same default device changes. It does this for any source of the change: a key binding, the Sound
settings page or an application. It sends nothing when the default device changes, because a different device has a
different level. These records carry the level as a fraction of `maxLevel` (`1.0`, so `1.2` is 120 percent), a level of `0`
while muted, and the device description as `label`. A level of `-1` with a maximum of `-1` is a status-only card without a
level bar, which no producer sends. Nothing targets feedback, so the daemon sends one record for each output Gnoblin lists
(`gnoblinctl --json output list`, the outputs that are on, read when the change happens), each with its own `monitorIndex`
and the connector as its one `outputNames` entry. Gnoblin 0.2 raises no OSD request of its own, so the daemon sends none of
that kind, and brightness has no producer: Gnoblin binds no brightness keys and reads no backlight. Every OSD card has the
same height (`Theme.osdHeight`), with or without a level bar or a detail line.

The desktop's OSD is the Gnoblin plugin `shell/plugins/osd` (see `design/surfaces/osd.md`). It does not read the status
daemon's socket: it follows the default output and input of Gnoblin's audio service by the same rule (a level step of more
than 0.004 or a mute flip on the same default device, gathered over 50 ms), and shows one card on every output for 1.5 seconds. Other
plugins and shortcuts ask for a card with the export `osd::show ICON LABEL [LEVEL [MAX]]`. It does not show the compositor's own
OSD requests, which have no Gnoblin equivalent. The card is `bingux_ui::desktop::osd_card`.

The desktop's search is the native Gnoblin plugin `shell/plugins/search`, which also reads the bare Super tap in the compositor's input
path (facts in `design/surfaces/search.md`). It does what `SearchOverlay.qml` does: the card, the application menu, the preview pane
of a file with its facts, pages, text, rich text and database tables, and the pictures of file rows, which come from the freedesktop
thumbnail cache and the installed thumbnailers (`thumbnailers/*.thumbnailer`). Data still comes from `bingux-searchd` over its socket
and from the preview worker; the plugin reads `previews.enabled`, `previews.prewarm` and `previews.max_megabytes` from `bingux.toml`.
The bar's search button, `search::open`, `search::close`, `search::toggle` and `search::query TEXT` reach it. Keys typed between the
tap and the moment the compositor gives the card the keyboard are held by the input filter and typed into the field in order, so a
quick "fir" is not lost to the window underneath. The preview of audio and
video is not drawn yet (see "The media pane" in the design page). Switch it on in `~/.config/gnoblin/config.kdl`:

```kdl
search {
    path "/path/to/libbingux_shell_search.so"
}
overview false         // the bundled overview opens on the same bare Super tap
```

The lock screen places its own copy of the card (`session_osd`) in the middle of each lock surface, fed by the status daemon's socket
above, and handles the volume keys itself, because the desktop plugin is hidden behind the lock and Gnoblin's key bindings do not
run while locked. See [Volume keys and feedback](locking.md#volume-keys-and-feedback).

OSD records are transient. The daemon does not cache them. A new socket client
receives only requests that arrive after its connection. The socket directory
has mode `0700`, and the socket has mode `0600`.

```json
{
    "protocolVersion": 2,
    "type": "osd",
    "monitorIndex": 0,
    "outputNames": ["DP-1"],
    "icon": "audio-volume-high-symbolic",
    "label": "Volume",
    "level": 0.75,
    "maxLevel": 1
}
```

`monitorIndex` identifies the request that a later OSD replaces. The shell must
not use it to select a screen. `outputNames` is a non-empty list of the physical
Mutter connector names in the logical monitor. It has at most 16 unique names.
Each name has at most 128 UTF-8 bytes, the total is at most 1024 bytes, and no
name contains a control character. Quickshell exposes the same connector as a
`ShellScreen.name`, so the shell renders the request on every matching screen
and must not fall back to a positional screen index.

`icon` is a themed icon name or an empty string. `icon` has at most 256 UTF-8
bytes. `label` has at most 2048 UTF-8 bytes. Neither string contains a control
character. `level` and `maxLevel` are finite values no less than `-1`. The shell
shows the level bar when `maxLevel` and `level` are non-negative. A zero maximum
from older compositor forwarding uses the standard maximum of one. The bar
uses `level / maxLevel`; the percentage uses `level * 100`, so amplified volume
can correctly show values above 100%. A tick marks normal volume on amplified
ranges. Negative levels or maxima represent status-only requests.

The lock screen keeps one request per monitor and replaces it when the next request for that monitor arrives. It expires every
request after 1.5 seconds, including a request whose output is not currently connected. Its OSD has no keyboard focus and an
empty pointer region, so it cannot block an application input event.

The card (`osd_card` of `bingux-ui`, on the lock screen in the lock's own palette) uses the shell's surface, radius and accent. Percentages use the same sliding counter as
the dock's badges, rolling in the direction of the value change. It separates the control name, optional device or mute detail,
percentage and level bar. Opening uses the shared scale and fade motion; closing retains the content while fading without scaling.
Repeated requests replace the content and restart the timeout. Reduced motion skips these animations.

The desktop's card, the `osd` plugin, is the same design. It is 360 by 100 logical pixels with a level bar, 360 by 80 without one, and 80 by 80 when it is the icon alone (an action the
hardware cannot do); on an output narrower than 392 px it is as wide as the output less 32. It sits 120 px above the bottom edge of every
output (the dock and the sidebar are not plugins yet, so it does not move for them). A card shown while another is up keeps the
same card: its bar slides to the new level over 120 ms and its count rolls, and the 1.5 second clock restarts. It takes no input:
a click goes through it. `design/surfaces/osd.md` has the geometry, tokens, motion and the differences from the QML that remain.

## Notification ownership

Gnoblin's services role owns `org.freedesktop.Notifications`, and the notifications plugin
(`shell/plugins/notifications`, `design/surfaces/notifications.md`) is its UI: it asks the service to serve with actions, icons
and persistence, and no markup, hyperlinks, body images or inline replies. A notification is a toast at the top right of the
primary output and a card of the history centre, which the bar's bell opens. The plugin is configured under the name
`bingux-notifications`, because `notifications` is Gnoblin's own block for the service, and Gnoblin's bundled toast plugin is
turned off so that only one draws them:

```kdl
notification-toasts false
bingux-notifications {
    path "/usr/lib/bingux/plugins/libbingux_shell_notifications.so"
}
```

The Control Centre uses the shared `ShellPopup` primitive, hosted in the same
layer window as notifications. Opening it slides the existing notification
cards below its controls; closing it returns them to the top-right position.
Expiry pauses while the Control Centre is open. Cards retain their delegates,
groups, gestures and actions, and overflow scrolls within the reserved area.
The control layout groups connectivity and display shortcuts, exposes sound
and session controls, and selects a playing MPRIS player (or the first available
player) for the shared `MediaControls` widget. The dock's app menu uses it directly,
and the compact `ControlCentreMedia` is a presentation wrapper around that
widget, including artwork caching/transitions, track-title scrolling, transport,
seek previews and elapsed/remaining time. The seek binding waits for the player
range to initialise, so a newly opened widget shows the current position.

Control buttons fade fixed-colour layers in opacity, preventing a dark flash
when hover leaves. Keyboard focus has its own outline. Detail pages restore
focus to their opener on Back or Escape; Escape on the overview closes the panel.
Bluetooth has a separate keyboard-accessible power switch, saved network
connections refresh while open and sort connected entries first, and the sound
slider supports keyboard steps and wheel input. Clear all retains notification
cards until their normal slide-out animation completes.

Toasts stack newest first, each its own card that slides in from the right over 420 ms and re-flows the others over 260 ms.
A toast stays for the time to read it (at least 4 s, at most 20 s, longer if the sender asked; `0` keeps it) and pauses
while the pointer is over it, pressed on it or swiping it. When its time is up, or it is swiped 48 px to the right or
closed with its button, it goes to the history, where its card stays until it is dismissed, cleared, or the sender
withdraws it. Opening the history archives every toast; Do Not Disturb (`org.gnome.desktop.notifications show-banners`)
sends new notifications straight to the history. A replaced notification keeps its card and time and shows again.
The history is kept in `$XDG_STATE_HOME/bingux/notifications/history.json` without buttons. Cards show the application's icon
at the left and the name, summary and body at the right, the time at the top right (replaced by a dismiss button while the
card is hovered) and, in a toast, a ring that fills as the time passes.
The column of toasts scrolls with the wheel (160 px a notch) when it is taller than the output less 52 px, and
each toast is cut to its output, so one sliding in from the right edge does not show on a neighbouring output. A toast that
arrives while you have been away for two minutes stays until you dismiss it. Dragging the head of a collapsed stack sideways
shows the card under it and rolls the count down by one; the history list scrolls under a maximum height; Clear all slides the
cards out before it removes them. Clicking a card with no default action raises a window of the application or starts it.
Other plugins reach it with `notifications::history` and `notifications::dnd` exports and the `bingux.panel.*` and
`bingux.notifications.*` events. What differs from the Quickshell shell is listed in the surface page.
Cards resolve the application name and missing icon from its desktop entry, with
sender metadata as a fallback. Hovering anywhere on a card pauses its remaining
expiry time, including over actions and the dismiss button. Expiry resumes when
the pointer leaves. Updates to a hovered card retain this pause.

Cards enter from the right with a 420 ms cubic ease-out and a subtle fade to
full opacity. Existing cards shift in 320 ms to make space before the entrance
finishes. Expired and closed
cards slide to the right at full opacity before their visual card is removed. Dragging right by 48 px
(or 15 percent of a narrow card) dismisses it. Shorter drags ease back into place. Grab a moving card and drag it left to
cancel dismissal and return it to its original position.
Set `BINGUX_REDUCED_MOTION=1` in the shell environment to make these transitions
instant. Notification cards do not request keyboard focus. Their pointer mask contains
only the visible card stack.

On software-rendered sessions, Bingux disables motion, backdrop blur, and
decorative shadows, and uses opaque versions of its panel, popup, and embedded
overlay colours. This includes the switcher, search results, lock and capture
surfaces, notifications, and dock folder previews.
Detection checks `BINGUX_SOFTWARE_RENDERING=1|0` first, then Gnoblin's
`gnoblinctl --json output list` renderer data, then the shell's Qt renderer.
When Qt reports OpenGL, Bingux checks the session's Xwayland renderer with
`glxinfo -B` when that command is available. Unknown renderer information keeps
the normal appearance. Set
`BINGUX_SOFTWARE_RENDERING=1` or `0` in the shell launch environment to force a
mode. `BINGUX_REDUCED_MOTION=1` continues to disable motion independently.

## Shared shell components

These QML components carry the look of every popup, dialog and message in the
shell. Use them instead of drawing a new bubble, a new grey line of text or a new
set of buttons. `shell/bingux/qmldir` lists them.

| Component                  | Use it for                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| -------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `StateMessage`             | Nothing here, still loading and that failed, in a popup, a list or a sidebar panel. One glyph (a spinner while loading), a title, an optional detail line and an optional action. `compact` sets it inside a list; stacked and centred it stands for a whole panel (`fill`). Tones: `neutral`, `success`, `warning`, `danger`. Control Centre, the calendar, Tailscale, the sidebar panels (Media, Tasks, Calendar), the search overlay, the services panel and the power options all use it. |
| `ShellNotice`              | A boxed message with a title and a body: a warning, a danger note, a confirmation or a plain fact. The tone sets the edge, the tint and a glyph, so the meaning never rests on colour alone. The installer's `InstallerNotice` is this component scaled with the installer card.                                                                                                                                                                                                              |
| `ShellDialog`              | A dialog over everything: one layer window, centred, with a `ShellDialogCard` (title, body, content, secondary and primary buttons). `tone: "danger"` makes the primary button destructive and puts keyboard focus on the safe one. Escape emits `dismissed`. Not Responding, the shortcut approval and the first-login introduction are all `ShellDialog`s.                                                                                                                                  |
| `ActionButton`             | `tone: "primary"` is the accent button for the one action a dialog is for; `tone: "danger"` is a tinted button with danger ink for an action that destroys or interrupts something.                                                                                                                                                                                                                                                                                                           |
| `ControlRow`, `SessionRow` | `destructive: true` gives a row the danger glyph, title and a faint tint (Log Out, Restart, Shut Down).                                                                                                                                                                                                                                                                                                                                                                                       |
| `SessionSlider`            | The one slider: `from`, `to`, `value`, an optional caption and value text above the track, arrow, Page, Home and End keys, a focus ring. White on the lock screen and greeter, the accent where it sets a value (the installer's shrink slider).                                                                                                                                                                                                                                              |

Off-state switches draw an opaque track and an edge at 3:1 or better against the
popup surface (`Theme.controlOffTrack`, `Theme.controlOffOutline`;
`tests/shell-contrast.test.py` holds the ratio).

## Desktop UI rules

- The top bar is a top-layer surface with a positive exclusive zone.
- The dock is a top-layer surface anchored to the bottom edge. It must not reserve work area unless a profile explicitly selects that behaviour.
- Search is an overlay surface. It asks for on-demand keyboard focus only while visible. It returns focus when it closes.
- Notifications and on-screen displays are overlay surfaces with no keyboard focus.
- All icon controls have at least a 24 by 24 pixel pointer target.
- Search supports typing, Up and Down, Enter, and Escape. Escape closes the surface and clears transient selection.
- Search command mode: a query whose first non-space character is `>` runs a program with arguments. The text after `>` is split into argv with shell-style quoting (single quotes, double quotes, and backslash escapes); no shell is started, so pipes, redirections, globs, and variable expansion are not interpreted. The result is labelled `Commands` with the subtitle `Run command` and is never mixed with applications or web results. Enter runs it. Escape clears the command text, and a second Escape closes the surface. If the program cannot be started, the surface shows `Could not run <command>.` and the launch feedback is cleared.
- The tray uses StatusNotifierItem and DBusMenu support. Right-click menus must come from the item when it exposes one.
- A profile with `bingux.networking.tailscale.enable` starts the official
  `tailscale systray` client as the profile user. It publishes a
  StatusNotifierItem, so the tray displays its state and delegates left-click
  and right-click menus without a Bingux-specific Tailscale implementation.
- Dock actions use `.desktop` entry actions. Gnoblin does not currently export a dynamic application-menu protocol for foreign toplevels. Do not claim that arbitrary in-window menus are available until a separate, versioned Gnoblin interface exists.
- Running apps that are not pinned sit after the pinned apps, in the order their windows opened. A new window in an app that is already in the dock moves that app to the end of the running section. Closing a window never reorders the others. Dragging an app sets its place until it opens another window. After a restart the dock keeps its saved order.
- A window with no matching `.desktop` entry gets its own dock item, named by its app ID, or its title when it has no app ID. The item has a stable `window-N` identity, where N counts windows in the order the dock first saw them. The dock does not show the process name, because the foreign-toplevel window list it reads carries no process ID.
- Dock folders ([dock-folders.md](dock-folders.md)) hold two or more apps and open a card of their apps above the dock. A drag onto a tile only reorders unless the pointer pauses over the middle of the tile, and other tiles slide aside only after a pause at their edge. A folder that falls below two apps is dissolved and the remaining app takes its place.
- When the last window of an app closes, its dock slot closes with the exit animation. The dock removes a slot that is still present about 400 ms after the animation should have ended, so a stuck animation cannot leave a gap.

## Search socket protocol v1

The transport is newline-delimited UTF-8 JSON. One record is one line. Each record is at most 64 KiB. The receiver must reject malformed JSON, records over the limit, unknown required fields, and protocol versions other than `1`.

Every request contains these fields:

```json
{
    "protocolVersion": 1,
    "type": "query",
    "requestId": "opaque-client-request-id"
}
```

`requestId` is an opaque ASCII string with 1 to 64 characters from `[A-Za-z0-9_-]`. It avoids JavaScript integer precision loss. A response that refers to a request must repeat the same `requestId`.

### Daemon-to-shell events

```json
{
    "protocolVersion": 1,
    "type": "show-search",
    "monotonicUsec": "123456789"
}
```

`show-search` and `gnoblin-super-release` integration records are legacy wire formats. The daemon no longer emits them; the shell accepts and ignores old show-search records during upgrades. Popup opening is owned by `binguxctl` commands, not by `config.kdl`.

```json
{
    "protocolVersion": 1,
    "type": "integration-state",
    "name": "gnoblin-super-release",
    "state": "ready"
}
```

`state` is `ready` or `unavailable`. The shell shows no error popup for an unavailable event source. It keeps normal search access available through the top-bar action.

### Shell-to-daemon requests

A query request is:

```json
{
    "protocolVersion": 1,
    "type": "query",
    "requestId": "q-01",
    "query": "firefox",
    "limit": 20
}
```

`query` is UTF-8 text with at most 512 bytes. `limit` is an integer from 1 to 50. The daemon returns zero or more partial result records followed by one completed record:

```json
{
    "protocolVersion": 1,
    "type": "results",
    "requestId": "q-01",
    "complete": false,
    "elapsedUsec": 820,
    "results": [
        {
            "resultId": "app:firefox.desktop",
            "providerId": "apps",
            "kind": "application",
            "title": "Firefox",
            "subtitle": "Web browser",
            "icon": "firefox",
            "score": 0.98
        }
    ]
}
```

`kind` is one of `application`, `file`, `folder`, `database`, `calculation`, `weather`, `chat`, or `action`. `title`, `subtitle`, and `icon` are plain text. The UI must render them as text, not as markup. `score` is a finite number from 0 through 1.

The completed record has `complete: true`. It can contain an empty `results` array. The daemon must discard results for a request that the client has superseded with a later request.

The shell sends `cancel` for an active query or activation when it replaces or closes the search
surface:

```json
{
    "protocolVersion": 1,
    "type": "cancel",
    "requestId": "q-01"
}
```

`cancel` is idempotent and produces no response. It applies only to the current request for the
same socket client. The daemon removes the chat route and releases its admission permit
immediately. A queued or running worker still drains the bounded work item, but it cannot deliver
a response after the route is cancelled. An HTTPS chat request that has already started cannot be
safely retracted. The daemon keeps at most four bounded worker executions and a bounded queue until
each worker returns. Provider protocol v1 has no cancellation record. If the daemon has already sent
an external activation to its provider, it cannot stop that provider action. It still discards the
later completion or failure event.

Activation is separate from a query:

```json
{
    "protocolVersion": 1,
    "type": "activate",
    "requestId": "a-01",
    "resultId": "app:firefox.desktop"
}
```

The shell never receives an executable command from a result. The daemon resolves the short-lived `resultId` and performs or forwards the action. It returns `activated` or an `error` record. A stale or unknown result ID fails without action.

Calculation activations copy the calculation result text to the configured `commands.clipboard` argument vector. The daemon writes UTF-8 text to the helper's standard input, closes the input, waits for a successful exit, and reports `provider-failed` on a write, exit, or two-second timeout failure. The command is profile-owned configuration and is never constructed from shell input.

An error record is:

```json
{
    "protocolVersion": 1,
    "type": "error",
    "requestId": "q-01",
    "code": "invalid-request",
    "message": "request is invalid"
}
```

Valid codes are `invalid-request`, `unsupported-protocol`, `unavailable`, `provider-failed`, and `unknown-result`. Error messages must not include a command line, secret, or stack trace.

For a rejected record with a valid `requestId`, the daemon returns that identifier. If it cannot
parse a valid identifier, it returns `requestId: "protocol-error"`. Clients must treat that value
as a connection-level protocol error, not as a response to an application request. The daemon
continues after a rejected complete record. It sends this error and closes the connection after an
invalid or oversized transport record.

## Search-provider contract v1

A provider is a long-lived, profile-trusted process. Its manifest is JSON and follows the same
version policy. Bingux discovers manifests only from configured profile paths. It does not scan
`PATH`, a network location, or arbitrary writable directories.

```json
{
    "kind": "bingux.search-provider",
    "protocolVersion": 1,
    "id": "apps",
    "displayName": "Applications",
    "command": ["/usr/libexec/bingux/bingux-provider-apps"],
    "startup": "eager",
    "priority": 100,
    "timeoutMs": 20
}
```

`id` matches `[a-z0-9]+(?:-[a-z0-9]+)*` and contains at most 64 bytes. `command` is a non-empty
argument array whose program path is absolute. Arguments must not be empty or contain NUL. The host
does not pass a shell string. `startup` is `eager` or `lazy`. `priority` is an integer from 0 to 1000.
`timeoutMs` is an integer from 1 to 10,000. Bingux rejects manifest files larger than 64 KiB.

The provider protocol uses newline-delimited UTF-8 JSON on standard input and standard output.
Each record is at most 64 KiB. The host sends this record after it starts a provider:

```json
{
    "protocolVersion": 1,
    "type": "hello",
    "hostId": "bingux-searchd"
}
```

The provider must return this record before the manifest timeout:

```json
{
    "protocolVersion": 1,
    "type": "hello",
    "accepted": true
}
```

The host gives each provider query a provider-local `queryId` that matches the same ASCII rule as
`requestId`. A provider must return one or more result records, then exactly one completion record:

```json
{
    "protocolVersion": 1,
    "type": "query",
    "queryId": "provider-query-01",
    "query": "firefox",
    "limit": 20
}
```

```json
{
    "protocolVersion": 1,
    "type": "results",
    "queryId": "provider-query-01",
    "complete": false,
    "results": [
        {
            "resultId": "firefox.desktop",
            "kind": "application",
            "title": "Firefox",
            "subtitle": "Web browser",
            "icon": "firefox",
            "score": 0.98
        }
    ]
}
```

Provider-local `resultId` values match `[A-Za-z0-9._:-]{1,128}`. The combined UTF-8 byte length of
`title`, `subtitle`, and `icon` must not exceed 24 KiB, and these fields must not contain control
characters. The host maps them to short-lived opaque socket result identifiers. Built-in application
results also include an optional `desktopId` field in the shell response. It identifies the installed
`.desktop` entry for dock pinning; `resultId` remains the opaque activation token. Shell clients must
accept this optional field. It is not part of the external provider response schema. The host may split a
provider result batch into multiple socket records to keep each record within 64 KiB. It never sends
a provider command or executable text to QML.

Activation is a separate provider record:

```json
{
    "protocolVersion": 1,
    "type": "activate",
    "activationId": "provider-activation-01",
    "resultId": "firefox.desktop"
}
```

The provider responds with `{"protocolVersion":1,"type":"activated","activationId":"provider-activation-01"}`
or with one `error` record containing the matching `queryId` or `activationId`. Valid provider
error codes are `invalid-request`, `unavailable`, and `provider-failed`. Provider protocol v1 has
no cancellation record. The host drops an activation that it has not sent to the provider. It
cannot retract an activation record that it has already sent.

The host starts eager providers before the first query, runs provider queries concurrently, and
enforces each manifest timeout. A malformed, oversized, out-of-order, or version-mismatched
provider record stops that provider and reports `provider-failed` for the affected request. A
provider must not make a network request on the query path. Weather reads a local cache. AI chat is
explicit user work after activation and has no instant-result promise. SQLite providers must use
configured, read-only queries with `?1` for the search text and `LIMIT ?2` for the result bound.
SQLite reads accept only regular files and stop after the built-in query deadline.

Provider code and manifests are trusted profile software. They run with the profile user
permissions. A manifest must not contain a secret. A provider that needs a credential receives a
profile-declared runtime secret path or environment variable from the user's secret manager.

## Performance rule

Focused protocol and unit checks cover the search daemon and status/OSD paths; the
standalone packaging checks also assert that the notification and OSD surfaces are configured.
The QML client repeats record and field-boundary validation in `SearchSocket.qml`, but these checks
do not execute QML functions. These checks do not establish runtime or VM behaviour.

Run the local socket regression benchmark from the repository root:

```sh
cargo test --release --manifest-path services/searchd/Cargo.toml \
  measures_warm_socket_query_latency -- --ignored --nocapture
# [benchmark] warm socket query: p95=<nanoseconds> max=<nanoseconds> samples=200
```

The benchmark is ignored by default and starts no application or file index worker, so filesystem scanning cannot affect
a sample. It warms only a calculation completion path and measures write, daemon dispatch, result encoding, socket
delivery, and JSON decoding. It does not prove the latency of a populated application index, filesystem search, SQLite,
external providers, or compositor paint. The Proxmox desktop exercise must measure those paths on the installed system.

File discovery uses `rg --files` or an equivalent background index refresh. It does not walk the file system synchronously for each keypress.

## Version policy

Version 1 records contain `protocolVersion: 1` and use closed field sets. An added or removed field,
a changed field meaning, or a required-field change requires a new protocol version and a separate
socket path. The v1 host rejects unknown fields and other versions rather than guessing.

## Sources

- Quickshell installation and package guidance: <https://quickshell.org/docs/v0.2.1/guide/install-setup/>
- Quickshell distribution and version guidance: <https://quickshell.org/docs/v0.2.1/guide/distribution/>
- Quickshell layer-shell surfaces: <https://quickshell.org/docs/v0.2.1/types/Quickshell/PanelWindow/>
- Quickshell foreign toplevels: <https://quickshell.org/docs/v0.2.1/types/Quickshell.Wayland/ToplevelManager/>
- Quickshell StatusNotifierItem support: <https://quickshell.org/docs/v0.2.1/types/Quickshell.Services.SystemTray/SystemTrayItem/>
- Quickshell notification server: <https://quickshell.org/docs/v0.2.1/types/Quickshell.Services.Notifications/NotificationServer/>
- Quickshell notification lifetime and action API: <https://quickshell.org/docs/v0.2.1/types/Quickshell.Services.Notifications/Notification/>
- Quickshell layer-shell pointer masks: <https://quickshell.org/docs/v0.2.1/types/Quickshell/QsWindow/>
- Gnoblin interface source: `~/dev/gnoblin/src/gnome-shell-overlay/js/ui/components/gnoblinControl.js`

Notifications from the same app form a collapsed stack with a count. Click the card to expand the group, then use Show less to collapse it. Groups follow their newest notification; individual notifications retain their expiry and dismissal behaviour. Overflow scrolls, with a transparent gradient over the bottom 64 pixels while more content remains below.
Collapsed app groups use progressively lower card opacity, down to 45%. Expanded cards and their background colours are fully opaque.
Expansion moves cards out from behind the group head without fading; collapse returns them behind it. Expanded groups retain their count and share a subtle enclosing background. The collapsed layers are the same notification delegates: their positions, insets and heights animate continuously between the two layouts, including when a transition is reversed.
Expanded groups use equal 6 px edge padding and 8 px gaps between cards. Backing cards keep their real geometry while their icons and contents fade away when collapsed and return on expansion.
The expanded backdrop belongs to the app group and survives removal of its head card, remaining while multiple items exist. With one item left, the backdrop fades away and the extra group padding is removed. Notification cards have soft downward shadows.
The head card uses a fully opaque surface colour. Group backgrounds start invisible and are shown only for expanded groups, avoiding an initial opacity flash.
When a new card covers the previous head of a collapsed group, the previous contents stay visible until the new card has settled, then fade out over 180 ms.
Dragging a collapsed group head progressively reveals the next card and its contents in proportion to drag distance; returning the head restores the original depth opacity.
During that drag, the next card also widens and rises towards the front-card position, then tucks back if the drag is cancelled. Promotion preserves its revealed geometry rather than resetting its inset.
A revealed successor keeps the stack-header height and shows the current count when multiple notifications will remain. The successor card count digits roll and crossfade towards the remaining count during dragging, while the outgoing card keeps its original count, and reverse on cancellation; the notification is only removed when dismissal completes. Only the final standalone successor sheds the group-control space.
Dragging a group head advances every backing card towards the preceding depth slot, including width, position and depth opacity. Deeper cards retain hidden contents; cancelling restores the whole stack.

Control Centre interaction and shared-window motion checks: `bash tests/control-centre.sh`; set `BINGUX_REDUCED_MOTION=1` to verify the instant-transition path.

Network, Bluetooth, Sound and Display open in-panel detail pages with a subtle 12 px, 160 ms eased crossfade and a back control. The page deck does not clip against its padding; the control centre uses the same shared opening animation as the calendar. Network connects saved profiles through NetworkManager; Bluetooth exposes paired-device connections; Sound selects PipeWire outputs. Full system-settings shortcuts handle pairing, new network credentials and display configuration.

The Control Centre closes through Escape, an outside click or its menu-bar toggle;
there is no header close button. Network separates saved connections from nearby
Wi-Fi, excludes container bridges and loopback interfaces, and supports explicit
connect/disconnect actions. New Wi-Fi setup opens Network settings. Bluetooth
shows paired and nearby devices, connection progress, and user-started discovery;
leaving the page stops discovery started by this panel. Pairing opens Bluetooth
settings. Sound includes separate output and microphone device selection, mute
and volume controls, with disabled states when hardware is unavailable.

Control Centre layout and interaction rules are defined in
[control-centre-design.md](control-centre-design.md). Detail pages share grouped
rows, selection checkmarks and one settings footer. Sound uses Output/Input tabs;
Network keeps saved profiles and VPNs behind Other connections; Bluetooth reveals
nearby devices only after Add a device. The overview omits the title and close button, and
Display opens system settings directly.

## The session configuration

Gnoblin is configured by `~/.config/gnoblin/config.kdl` alone. Bingux's part of it is one file, `gnoblin/bingux.kdl` in the
source, installed as `share/gnoblin/conf.d/bingux.kdl`. `make install-user` links it into `~/.config/gnoblin/conf.d/` and puts
`include "conf.d/*.kdl"` at the top of `config.kdl` (a package install leaves that to you: `include "/usr/share/gnoblin/conf.d/*.kdl"`,
see [package management](package-management.md#after-installing)). A line of your own below the include wins over the file.

The file holds:

| Part                                   | What it does                                                                                                                                                                                                                                                             |
| -------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| One block for each shell plugin        | `wallpaper`, `bingux-notifications`, `top-bar`, `control-centre`, `dock`, `osd`, `switcher`, `bingux-capture`, `emoji`, `window-tools`, `bingux-window-frames`, `search` and `sidebar`, each with its installed `path` and its own settings written with their defaults. |
| The bundled plugins the shell replaces | `window-switcher`, `window-frames`, `window-menu`, `alerts`, `notification-toasts`, `overview`, `launcher` and `lock-screen` are `false`, each with the surface that replaces it beside it.                                                                              |
| `safe-areas true` and `window-state`   | Windows stay clear of the bar; new windows may take the focus (wl-copy needs it) and a drop at a screen edge tiles.                                                                                                                                                      |
| `autostart`                            | `bingux-statusd` and `bingux-searchd`, the programs that stay programs. A session with `bingux.target` enabled leaves them to their systemd units; any other starts them itself.                                                                                         |
| `idle` and the `bingux-lock` shortcut  | Super+L, logind's lock request and the lock before sleep start `bingux-lock` (or ask bsm), as `docs/locking.md` says.                                                                                                                                                    |

Gnoblin loads plugins in the order their blocks are written, and a plugin that reads another's export when it starts comes after
it: the notifications plugin is before the top bar. To change a setting, write the block again after the include in your own
`config.kdl` (a plugin's settings merge by where each line is written, see Gnoblin's configuration files), or save a change in
place; Gnoblin applies it when the file is saved. Take a surface out by writing its plugin's name and `false`.

A plugin that merges later gets its block in the same change: the `path` the installer writes (`SHELL_PLUGINS` in
`scripts/install-shell.py` and `SHELL_PLUGIN_CRATES` in the `Makefile` list the plugins; `tests/standalone-install.py` fails when
they and the file disagree), its settings with their defaults, and a `false` line for the bundled plugin it replaces.

`gnoblinctl config validate` checks the file, and `gnoblinctl plugin list` shows each plugin's state, its library and the reason
one did not start. The Control Centre, the sidebar, capture and the emoji picker are plugins with blocks like the others, and the session
file starts no Quickshell program for any of them.

The emoji picker opens beside the caret of the focused text field and types its choice there. Both come from the compositor's seat,
which reads the application's `zwp_text_input_v3`: `Seat.caret` is the caret's rectangle, `Seat.text_input` says a field can be typed
into, and `Seat.commit_text` types into it. The picker reads the caret and whether there is a field when it opens, closes first when a
choice is made (which gives the keyboard back), and types when the seat says the application's field is enabled again. A card opened
over no field says so at once, and a wait ends when another window takes the keyboard, in both cases with a notification and no
typing. `design/surfaces/emoji.md` has the details.

### Programs the plugins start

A login started by a display manager or by bsm gives the compositor no `BINGUX_*` variable and no command-link folder on `PATH`.
The installer puts the programs in `<prefix>/bin` and `<prefix>/libexec/bingux`. Nothing tells a plugin where its own library is
installed (Gnoblin loads an unlinked copy of it, and the `path` of a block is the host's key, which `Gnoblin::config` leaves out of
the plugin's view), so the block of each plugin that starts a program says the prefix, and the installer writes the install's own:

```kdl
top-bar {
    path "/opt/bingux/lib/bingux/plugins/libbingux_shell_top_bar.so"
    prefix "/opt/bingux"
}
```

`wallpaper`, `top-bar`, `control-centre`, `dock`, `switcher`, `bingux-capture`, `emoji`, `window-tools` and `search` have it. One function reads it for every plugin
(`bingux_shell_host::install`, called by `start` and by a plugin's `run` before it makes anything that starts a program), for a
system prefix, `/opt/bingux` and a user prefix alike:

| Need                                              | Variable (an override), else                                                                                              |
| ------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------- |
| Settings (the desktop menu, the first-login card) | `BINGUX_SETTINGS_BIN`, else `<prefix>/bin/bingux-settings`                                                                |
| The sound meter of the switcher's badges          | `BINGUX_AUDIO_METER`, else `<prefix>/bin/bingux-audio-meter`                                                              |
| The process helper of the top bar                 | `BINGUX_HELPER_BIN`, else `<prefix>/bin/bingux-helper`                                                                    |
| The Python helpers (the search preview's worker)  | `BINGUX_HELPER_DIR`, else `<prefix>/libexec/bingux/shell`                                                                 |
| The dock's application launcher helper            | `BINGUX_APP_LAUNCHER_HELPER`, else `launch-application.py` from `BINGUX_HELPER_DIR`, else `<prefix>/libexec/bingux/shell` |
| The lock screen of the Control Centre             | `BINGUX_LOCK_BIN`, else `<prefix>/bin/bingux-lock`                                                                        |
| The capture worker and the notification program   | `BINGUX_SHELL_CLIENT`, else `<prefix>/libexec/bingux/bingux-shell-client`                                                 |
| The clipboard program of a capture                | `BINGUX_IMAGE_CLIPBOARD`, else `<prefix>/libexec/bingux/bingux-image-clipboard`                                           |

A variable that is set and not empty wins; the variables are for tests and development. A block with no `prefix` (a plugin's own test
config, a build folder) leaves the bare program name to `PATH`. `tests/desktop/session/test_installed_session.py` starts the installed
session with each of these variables blank and `PATH` without the prefix, and checks each program runs from the prefix.

`tests/desktop/session/test_installed_session.py` starts Gnoblin on the file an install wrote and drives each plugin with real input.

## Wallpaper

The `wallpaper` plugin (`shell/plugins/wallpaper`, facts in `design/surfaces/wallpaper.md`) draws the picture under the
windows of every output and opens the desktop menu. Switch it on in `~/.config/gnoblin/config.kdl`:

```kdl
wallpaper {
    path "/usr/lib/bingux/plugins/libbingux_shell_wallpaper.so"
}
```

- Picture: `desktop.wallpaper` in `bingux.toml` (Settings writes it). An absolute path to a PNG, JPEG or WebP file is shown as it
  is; a path that cannot be read keeps the picture that is on show. An empty setting uses the GNOME background
  (`picture-uri-dark`, then `picture-uri`), and another format is converted to a cached PNG with `magick`. With no picture
  Gnoblin's own background shows. A change of the file is picked up within a second.
- Size: the picture is decoded at the output's own pixels, covering the output and cropped at the middle. An output over
  Gnoblin's limits on a buffer (8192 pixels on a side, 32 MiB) is drawn in tiles, never made smaller.
- Motion: the first picture of an output fades in over 900 ms while it zooms from 1.06 to 1 over 1100 ms; a later picture
  cross-fades over 600 ms. Reduced motion (`BINGUX_REDUCED_MOTION=1`, Gnoblin's `reduced-motion`, or a renderer with no
  `program` effects) shows the picture at once. `BINGUX_CONTINUING=1` skips the zoom.
- Menu: right-click empty desktop. Open Terminal runs `xdg-terminal-exec`; Bingux Settings, Display Settings and Change
  Background… run `bingux-settings` (or `BINGUX_SETTINGS_BIN`) with no page, `display` and `background`. A program that is missing
  gives a notification such as "Could not open Terminal". The card is the shell's menu (`bingux_ui::desktop::desk_menu`): Down
  and Up light the rows, Enter or Space starts the lit one, Escape and an outside click close it, and it opens on the output
  that was clicked.

## Desktop items plugin

The `desktop-items` plugin (`shell/plugins/desktop-items`, facts in `design/surfaces/desktop-items.md`) shows the contents of the
desktop folder (`xdg-user-dir DESKTOP`, usually `~/Desktop`) on the desktop, as the Files app's icon view draws a folder. Switch
it on in `~/.config/gnoblin/config.kdl`, after the wallpaper:

```kdl
desktop-items {
    path "/usr/lib/bingux/plugins/libbingux_shell_desktop_items.so"
    prefix "/usr"
    outputs "primary"   // "primary": the primary output; "all": every output, each with the places of its own files
    icon-size 64        // 48, 64, 96, 128 or 192
    folder "/path"      // another folder than the desktop folder
}
```

- Files: a `.desktop` file that names an application is drawn as that application (its icon and name) and a double click or
  Enter starts it through the launcher the dock uses; any other file opens with its default application (`xdg-open`).
  Selection, the rubber band, the arrow keys, rename (F2), Delete (to the Trash) and the item menu are the Files app's.
- Places: each file keeps its cell on a grid; a drag moves it by whole cells and the place is kept in
  `$XDG_STATE_HOME/bingux/desktop-items.json` across restarts. A file added from another program shows at once and takes the first
  free cell going down the first column.
- Apps: carry an app out of the dock and let go over the desktop, and its launcher is written into the folder.
- Empty desktop: a left press clears the selection and starts a rubber band; a right press opens the wallpaper's desktop menu.
- Environment: `BINGUX_DESKTOP_DIR` and `BINGUX_DESKTOP_STATE` name another folder and state file; `BINGUX_REDUCED_MOTION=1`.

## Control Centre plugin

The `control-centre` plugin (`shell/plugins/control-centre`, facts in `design/surfaces/control-centre.md`) is the quick-settings
card and the pages behind it. Switch it on in `~/.config/gnoblin/config.kdl`:

```kdl
control-centre {
    path "/path/to/libbingux_shell_control_centre.so"
}
```

- Opening: the bar's Control Centre control emits `bingux.panel.request` with the control's rectangle, and the card opens under
  it with its right edge on the control's. `gnoblinctl plugin call controls::panel open|close|toggle|status` and
  `gnoblinctl plugin call controls::page network|bluetooth|audio|display|vpn|power|customise [--input]` open it with no control
  (at the right, under the bar). Escape goes back a page, then closes; an outside click closes; another panel opening closes it.
- Data: sound, media and the battery from Gnoblin's services; network, Bluetooth, VPN, power modes and night light from
  `bingux-system`; Do Not Disturb from `org.gnome.desktop.notifications show-banners`; the public address from `curl` when
  `privacy.public_ip_lookup` is on; Keep Awake holds `gnome-session-inhibit` (or `BINGUX_SESSION_INHIBIT`, or `systemd-inhibit`).
- Tiles: `desktop.control_centre` (the five optional tiles) and `desktop.control_order` in `bingux.toml`; while the first is unset
  the Customise page writes `controls.json` in `$XDG_STATE_HOME/bingux/control-centre`.
- Power options: Suspend, Log Out, Restart and Shut Down ask for a confirmation, then fade each output to black over 300 ms (the
  overlay comes over the card too), wait 50 ms and call the compositor's `gnoblin.session` method `suspend`, `logout`, `reboot` or `poweroff` (the plugin's `session_call`, a
  verb of the plugin SDK). A refused request brings the screen back and says "Could not complete this request. Try again."
- Motion: the card fades in over 160 ms and grows from 0.9 about the middle of its top edge, starting when its first picture is
  there, and fades out over 120 ms; pages slide 12 px over 160 ms; the card's height follows its page over 180 ms once it has
  opened. `BINGUX_REDUCED_MOTION=1` skips all of it, and so does the software renderer (the flat look), as in the QML.
- Keyboard: a page opened with Enter on a control takes the keyboard on its back button, and going back from that button gives the
  keyboard to the control again. A list that scrolls fades at its edges (the glass look).
- Threads: network, Bluetooth, VPN, power, GSettings and public-address reads and writes run on workers that end when the plugin
  reloads, and answer through the plugin thread; nothing blocks the compositor's plugin thread. The card's card look (corners,
  outlines, blur) follows the desktop's scheme and accent as they change.

## Developing a plugin library

A shell plugin is a library (`libbingux_shell_<surface>.so`) in the compositor's process, so rebuilding it reloads it in the running
session (`path` in its `config.kdl` block; see "Write a plugin" in Gnoblin's documentation). Gnoblin never unmaps a retired library:
every reload leaves the old one mapped, about 40 MB of address space and of the unlinked copy's disk space each, and after 32 retired
libraries it refuses the next reload and logs a message that says to restart. Check with `gnoblinctl status` (it shows the retained
libraries). After many rebuilds, log out and in, or end the devkit window and start it again; saving `config.kdl` does not give the
space back. The plugin's threads and child programs end when its generation retires; a thread that is still busy is left alone
(a decode of a large picture), so a reload during a decode is safe but the thread finishes in the background.

## Window switcher

Alt+Tab is one native Gnoblin plugin (facts in `design/surfaces/switcher.md`): `switcher`, a library of the compositor's process.
It binds the chords and watches the modifier keys on the compositor's input path (an input filter), draws the strip and focuses
the window. Turn Gnoblin's bundled `window-switcher`, `window-menu` and `alerts` off, or two of each answer one chord:

```kdl
window-switcher false
window-menu false
alerts false
switcher {
    path "/path/to/libbingux_shell_switcher.so"
}
```

- Chords: `Alt+Tab` and `Alt+Shift+Tab`, `Super+Tab` and `Super+Shift+Tab`. The session lasts while the modifier is held.
- The strip: one card for each window, in Gnoblin's focus history with the focused window first, centred on the focused window's
  output, each with a live picture of its window and the application's icon and the window's title. The first step chooses the
  second window (the last one going backwards, the only one if there is one). Tab or Right steps on, Shift+Tab or Left back, and
  both wrap. The chosen card is on a plate.
- Using the choice: let go of the modifier, Return or Enter, or press a card with the primary button. Changing nothing: Escape, or
  a press outside the strip. Every other key is taken while the strip is open.
- `bingux/switcher.json` in the config directory has two keys: `enabled` (false leaves the chords alone) and `showDelay` (0 to
  500 ms): a tap shorter than the delay switches windows with no strip. A file with another key or a value of the wrong kind
  is refused whole and the preferences in use stay.
- The strip appears whole and fades out over 100 ms; with reduced motion (`BINGUX_REDUCED_MOTION=1`, Gnoblin's `reduced-motion`,
  or a renderer with no `program` effects) it goes at once. A card's icon has a sound badge while its application plays sound and
  the count of its notifications in the history.

## Window tools

The `window-tools` plugin (`shell/plugins/window-tools`, facts in `design/surfaces/window-tools.md`) is the window menu, the
not-responding dialog, the display labels, the hint of a move or a resize and the first-login card. Turn Gnoblin's `window-menu`
and `alerts` off, or two of each answer:

```kdl
window-menu false
alerts false
window-tools {
    path "/path/to/libbingux_shell_window_tools.so"
}
```

- Window menu: a right click on a window's title bar, or Alt+Space for the focused window. The card is 1 px from the point, slid in
  under the bar's 40 px, over the dock's 112 px and 8 px from the sides, and it goes to the other side of the point when it has no
  room. Rows: Hide (not on a hidden window), Maximize or Restore, Move, Resize (not on a maximised window), Always on Top (ticked
  while on), Move to Workspace Left and Right where there are several workspaces, Move to Monitor Up, Down, Left and Right towards
  the nearest output that way, and Close. "Always on Visible Workspace" is not offered: the compositor has no sticky windows.
  Escape and a press outside close the menu.
- Move and Resize, from the menu or Alt+F7 and Alt+F8, are the keyboard mode: the arrow keys change the window, Return keeps it and
  Escape puts it back. A hint card in the output's top left, 20 px in, says so until the mode ends.
- Not responding: a window that stops answering gets one dialog at a time, in the middle of the output. Wait, or Escape, hides it until
  the window answers again; Force Quit ends the program.
- Display labels: `gnoblinctl plugin call window-tools::identify '["DP-1","HDMI-A-1"]'` puts a large number over each connector's
  name in the middle of its output, numbered in the request's order, for five seconds. `window-tools::identify-hide` clears them. A
  request holds 1 to 16 distinct connector names, and a name that is not an output labels nothing.
- First login: a card of the shortcuts this desktop sets up, shown a second after the plugin starts to a person who has no
  Bingux files. A person who has some is recorded as done and never sees it. `window-tools::intro` takes `show`, `dismiss` and
  `status`. The record is `$XDG_STATE_HOME/bingux/first-login/intro.json`.

## Window frames

The Bingux desktop turns Gnoblin's bundled `window-frames` off and loads the `bingux-window-frames` plugin
(`shell/plugins/window-frames`) in its place. It draws the titlebar and resize handles of windows the compositor frames with
bingux-ui's own header bar, one live root for each window. Use and settings are in [Window frames](window-frames.md), the facts in `design/surfaces/window-frames.md`.

```kdl
window-frames false
bingux-window-frames {
    path "/path/to/libbingux_shell_window_frames.so"
}
```

The GTK helper `bingux-frame` and the `frame-renderers` settings are removed: Gnoblin dropped the protocol they used.

## Not Responding dialog

With the `window-tools` plugin on ([Window tools](#window-tools)) the plugin draws this dialog and the text below is what the
Quickshell shell does.

Gnoblin reports a client that stops answering liveness pings as `unresponsive` on its window record and
sends `gnoblin.window.changed`. Bingux listens for that change and shows one dialog at a time with
two choices: **Wait** hides it until the window changes state again, and **Force Quit** runs
`gnoblinctl window kill ID`, which sends SIGKILL to the application. The dialog closes when the
window recovers or goes away. Force Quit is the dialog's destructive button; Escape is the same as
Wait. If the kill command fails, the dialog stays open and the shell logs the exit code. The dialog needs Gnoblin with `window.kill`; the ping timeout is
`window_management.check_alive_timeout`.

## First-login introduction

With the `window-tools` plugin on ([Window tools](#window-tools)) the plugin draws this card and keeps its record, and the text
below is what the Quickshell shell does.

`FirstLoginIntro.qml` shows a card of the shortcuts this desktop configures:
Super for search, Super+period for emoji, Alt+S for capture, Alt+Tab and Super+Tab
for windows, Super+Space for input sources, Super+Z for snap layouts, and the
wallpaper, clock and indicator menus. **Open Settings** opens Bingux Settings and
**Got it** closes it; Escape is the same as Got it. The card is a `ShellDialog`. The card is an overlay that
takes keyboard focus only while open and never delays startup or shortcuts.

Completion is stored as `first-login/intro.json` in the shell's Quickshell state
directory (`Quickshell.statePath`), containing `{"version":1,"completed":true}`.
Only a dismissal records completion, so closing the shell without dismissing shows
the card again on the next login. On the first run with no state file, the shell
checks for the files only user action writes (`bingux.toml`, `switcher.json`,
`extensions.json`, Control Centre controls, emoji recents). If any exist, the
card is recorded as complete without being shown. Reduced motion
(`BINGUX_REDUCED_MOTION=1`) removes the fade.

Reopen it with `binguxctl ipc introduction show`, or from Settings, Desktop,
Introduction. `binguxctl ipc introduction dismiss` closes it and records completion.

## Keyboard layout switcher

The right-hand top-bar layout label opens the shared keyboard-layout popup.
Super+Space advances through configured sources immediately; Super+Shift+Space
cycles backwards. The popup stays visible while Super is held and closes on release, without
taking keyboard focus from the application. A manual click opens the normal
interactive menu. The top bar uses GNOME’s disambiguated short labels such as `en₁` and `en₂`. Rapid key presses queue the latest requested
source instead of dropping input during a change.

Bingux releases GNOME's `switch-input-source` and
`switch-input-source-backward` bindings and registers its own through the shared
compositor shortcut transport. Gnoblin's `[shell] input-source-switcher = false`
option disables the native keyboard popup without disabling input sources.

Top-bar controls can be rearranged with Ctrl + drag. The control follows the pointer,
while its neighbours slide aside with the shared dock displacement animation. On release,
it eases into its slot before the new order is saved.
Release outside the bar or overflow menu to cancel. Normal clicks keep their usual action.
The overflow menu supports the same gesture within its list. Search and the centred clock
remain fixed. The order is saved in `$XDG_CONFIG_HOME/bingux/top-bar.ini` (by default
`~/.config/bingux/top-bar.ini`) and restored after reloads and restarts. Hidden controls
keep their saved position.

## Workspace change feedback

After a completed workspace change, Bingux shows a short label naming the new workspace
(`Workspace 2` and its name) centred above the dock on the output that has focus. The label appears
whether the change came from a keyboard shortcut or from the compositor bridge. It hides
itself 1.2 seconds after the last change. Repeated changes replace the label and restart that
hold, so only one label is ever shown. The label never takes keyboard focus, does not
intercept pointer input, and does not change the workspace selection. With reduced motion
enabled (`BINGUX_REDUCED_MOTION=1`) it appears and hides without fading.

The label is driven by the `gnoblin.workspace.activated` event from Gnoblin's windows
subscription. Only real changes of the active workspace produce it; creation, removal and
rename events do not. The feature needs Gnoblin with the windows subscription (API 1.1 or
later). Older compositors send no activation event, so no label is shown.

With the `window-tools` plugin on ([Window tools](#window-tools)) the label is its workspace change card, and the text above is what
the plugin does too, with these differences: it follows the `shown` signal of each Gnoblin workspace rather than the windows
subscription (so it needs no API version), it numbers the changes itself as they arrive (a change is never older than the one before),
and it stands 16 pixels over the dock's measured top edge plus the dock's padding of 8 (`bingux_shell_host::dock_edge`: 120 pixels up
with the default dock, and while no dock reports), as the OSD does. The card is a free popup that takes no input and
no keyboard, so a click under it reaches the window; it fades in over 160 ms and out over 180 ms, and appears and goes at once when
the renderer draws no effects or motion is reduced. `tests/desktop/session/test_window_tools.py` has its session tests; the regression
test below is the Quickshell shell's.

The regression test `tests/workspace-change.py` runs only inside Gnoblin's private test session, because it
asserts `WAYLAND_DISPLAY` starts with `gnoblin-gs-`. It is not part of `make check-session`. Run it from
that session with `QS_TEST_BIN=build/bingux-shell/quickshell/src/bingux-shell QML_IMPORT_PATH=build/qml python3 tests/workspace-change.py`.

## Display identification

With the `window-tools` plugin on ([Window tools](#window-tools)) the labels are asked for with its `window-tools::identify`
export, and the text below is what the Quickshell shell does.

`binguxctl identify show CONNECTOR...`, and the Identify action on Settings' Displays page, ask the shell to label each output with its number and connector name. The number is large and centred on its output, with the connector name beneath it. Labels show for five seconds. A repeated request replaces them and restarts that hold, so they never stack. `binguxctl identify hide` clears them at once. Labels are click-through and never take keyboard focus. They fade in and out using the shell's motion tokens; with reduced motion enabled (`BINGUX_REDUCED_MOTION=1`) they appear and hide without fading.

Numbers follow the request order, and each connector is matched to an output by name. A connector with no output still takes its number but draws no label, so the numbers still match the Displays page. Any change to the output list, such as a hotplug or layout change, clears every label. A number therefore never stays on a connector that was unplugged or reassigned.

Settings sends every display in its page order, including disabled displays. Each display group shows the same number in its Number row. The shell accepts 1 to 16 unique connector names made of letters, digits, dots, underscores and dashes.

`tests/identify.qml` covers replacement, ordering, rejected payloads, hide, expiry, click-through and hotplug. `tests/identify.py` runs it in headless Sway as part of `make check-session`.

## Tablet-pad help

Gnoblin 0.1 sent `gnoblin.input.pad-help-requested` over its control socket when a tablet pad's configured `help` button was
pressed, and `bingux-statusd` forwarded it as one newline-delimited JSON record on `$XDG_RUNTIME_DIR/bingux/pad-help-v1.sock`.
Gnoblin 0.2's configuration has a `pad-button` action `help` ("Ask the plugin to show pad help"), but the SDK has no hook,
event or signal that carries the request to a plugin, so the daemon no longer opens that socket and nothing on 0.2 can ask
for the card. What a plugin needs is written in `design/surfaces/window-tools.md` ("What the Gnoblin SDK cannot do yet"). The
card below is the QML surface that waits for the record, and its tests feed it a record of their own.

The record is `protocolVersion` 1, `type` `pad-help`, `monitorIndex`, `outputNames`, `editionMode`, `device`
(`id`, `name`, `deviceType`), `buttons` (`button`, optional `label`, optional `modeGroup`), `modeGroups`
(`group`, `modeCount`, `switchButtons`) and `features` (`type` of `ring`, `strip` or `dial`, `index`, optional
`positiveLabel` and `negativeLabel`), and `{"protocolVersion":1,"type":"pad-help-clear"}` clears it.

The card names the device and lists its buttons, mode groups, rings, strips and dials. A control with no
label from the input stack shows as unlabelled instead of blank. Only one card exists: a new request replaces
the old one, on whichever output it names. The card closes after 10 seconds, on Escape, on a clear record, or
when the shell's socket to `bingux-statusd` drops. While it is open it holds exclusive keyboard focus so Escape
reaches it, and pointer input outside the card passes through. With reduced motion enabled
(`BINGUX_REDUCED_MOTION=1`) it appears and hides without fading.

`tests/pad-help.qml` and `tests/pad-help.py` check the surface in headless Sway with a stand-in server: replacement,
missing labels, Escape, expiry and clearing on disconnect. The surface test runs in `make check-session`.
