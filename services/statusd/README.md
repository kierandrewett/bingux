# Bingux status service

`bingux-statusd` publishes desktop metrics through
`$XDG_RUNTIME_DIR/bingux/metrics-v1.sock`. A managed Bingux installation starts
it through `bingux.target` in the Gnoblin session.

The service also reports microphone capture owners through PulseAudio or
PipeWire's PulseAudio interface. It uses `pactl subscribe` to follow changes
and bounded JSON snapshots to identify applications and input devices.
Sink monitors, peak meters and corked streams do not count as microphone
captures. Muted capture streams remain listed with `muted: true`.

It also follows the default output and input for the volume and microphone card
of the lock screen. A record goes to `osd-v2.sock` when the level or mute state
of the same default device changes, one for each output Gnoblin lists
(`gnoblinctl --json output list`, read when the change happens). The protocol is
in [docs/desktop-shell.md](../../docs/desktop-shell.md#osd-socket-protocol-v2).
The desktop's own card is the `osd` plugin, which reads Gnoblin's audio service
and never this socket.

The daemon also answers the session's lock requests: it follows
`gnoblinctl --json session watch` and starts `bingux-lock.service` on the
session object's `lock_requested` and `before_sleep` signals.

## What the daemon takes from Gnoblin

Gnoblin 0.2 serves no `compositor-v1.sock`, the control socket of Gnoblin 0.1
that the daemon used to subscribe to for input sources, privacy state, monitors,
OSD requests and tablet-pad help requests. A plugin reads the same things
natively, from the `gnoblin` crate's services and tree, and a client reads what
it can from `gnoblinctl`. This is where every piece of Gnoblin-derived data
went, who reads it on 0.2, and where it comes from there:

| Data                                      | Was                                                    | Consumers on 0.2                                                                                            | Source on 0.2                                                                                                                                                                       |
| ----------------------------------------- | ------------------------------------------------------ | ----------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| CPU, memory, network, hardware, processes | the metrics record, from `/proc` and `/sys`            | the `top-bar` plugin (readout, metrics popup); the lock client's monitor pill (`shell/lock/src/statusd.rs`) | the daemon, unchanged: no Gnoblin data                                                                                                                                              |
| Input sources and the current one         | `inputSources`, `currentInputSource`                   | the `top-bar` selector; the lock client's selector (`shell/lock/src/layouts.rs`)                            | the main seat's `input_sources` and `active_input_source` for the `top-bar` plugin (`shell/plugins/top-bar/src/sources.rs`); none for the lock client, whose selector never appears |
| Privacy: camera, microphone               | `privacyAvailable`, `microphone*`                      | the `top-bar` plugin                                                                                        | the plugin itself: Gnoblin's `Privacy` and `Audio` services (`shell/plugins/top-bar/src/sources.rs`)                                                                                |
| Privacy: screen sharing, location         | `screenSharing*`, `locationInUse`                      | none                                                                                                        | none in the pinned SDK (gap in `design/surfaces/top-bar.md`)                                                                                                                        |
| Microphone captures                       | `microphoneCaptures`                                   | none on 0.2 (the bar lists them from `Audio` streams); `PrivacyState.qml`                                   | the daemon's `pactl`, not Gnoblin; stays until the QML that reads it goes                                                                                                           |
| Volume and microphone feedback            | `osd-v2.sock`, from `pactl`                            | the lock client's card (`shell/lock/src/osd.rs`)                                                            | the daemon's `pactl`; the outputs it names come from `gnoblinctl --json output list`                                                                                                |
| Volume and microphone feedback, desktop   | the same records                                       | none: the `osd` plugin reads Gnoblin's `Audio` service (`shell/plugins/osd/src/service.rs`)                 | the plugin itself                                                                                                                                                                   |
| OSD requests of the compositor            | `gnoblin.osd.requested` on `osd-v2.sock`               | none                                                                                                        | none: Gnoblin 0.2 raises no such request (gap in `design/surfaces/osd.md`)                                                                                                          |
| Monitors                                  | the `monitors` snapshot, for OSD targets               | the daemon, to name the outputs of a feedback record                                                        | `gnoblinctl --json output list`                                                                                                                                                     |
| Tablet-pad help requests                  | `gnoblin.input.pad-help-requested`, `pad-help-v1.sock` | `PadHelpState.qml` and `PadHelpSurface.qml`, which run only in the Quickshell session of Gnoblin 0.1        | none: Gnoblin 0.2 has no pad-help request (gap in `design/surfaces/window-tools.md`)                                                                                                |
| Lock and sleep requests                   | `gnoblinctl --json session watch`                      | the daemon, to start `bingux-lock.service`                                                                  | the session object's signals, as before                                                                                                                                             |

The daemon no longer opens `pad-help-v1.sock`, and `metrics-v1.sock` no longer
carries `desktopStateAvailable`, `inputSources`, `currentInputSource` or any
privacy field. The Quickshell QML that reads them (`Metrics.qml`,
`PrivacyState.qml`, `PrivacyIndicators.qml`, `InputSourceSelector.qml`,
`PadHelpState.qml`) treats their absence as "not available", as it does for an
older daemon, and goes with the QML shell.

The capture fields supplement the privacy state a client reads elsewhere:

| Field                         | Type                     | Meaning                                                                                |
| ----------------------------- | ------------------------ | -------------------------------------------------------------------------------------- |
| `microphoneCapturesAvailable` | Boolean                  | `true` after a successful audio query; `false` before initialization or after failure. |
| `microphoneCaptures`          | Array, up to 32 captures | Current owners; empty when unavailable or when no stream captures audio.               |
| `app`                         | String                   | Application name; defaults to `Unknown application`.                                   |
| `appId`                       | String                   | Application ID or executable name; empty if unknown.                                   |
| `device`                      | String                   | Input description or name; defaults to `Audio input`.                                  |
| `muted`                       | Boolean                  | `true` when the stream or source is muted; otherwise `false`.                          |

Capture strings contain at most 128 bytes and no control characters. Inspect
the audio server's application and device properties with
`pactl -f json list source-outputs` and `pactl -f json list sources`.
For example, an active recorder can produce:

```json
{
    "microphoneCapturesAvailable": true,
    "microphoneCaptures": [
        { "app": "Recorder", "appId": "org.example.Recorder", "device": "Built-in microphone", "muted": false }
    ]
}
```

When a compatible status service sends the capture feed, Bingux uses it and stops its Python
microphone watcher. Older status services and installations without an
active status service retain the Python watcher. If the status feed becomes
stale, Bingux starts that fallback again. An audio-server failure reports
unavailable capture data through the status service while it reconnects.

## Network data usage recording

The daemon also hosts the recorder of the `bingux-data-usage` crate on its own
thread, so no extra service is needed. Once a minute it adds the traffic of
Ethernet, Wi-Fi, mobile and VPN interfaces to
`$XDG_DATA_HOME/bingux/data-usage.sqlite3` (`~/.local/share/bingux/` by
default); Bingux Settings reads it for the Data usage page. The recorder is
independent of the metrics feed: a full disk or a damaged database is logged to
stderr at most once a minute, recording retries, and the feed is never
affected. When the daemon stops the recorder finishes its round and stops with
it. See `crates/data-usage/README.md` for the schema, retention and
reset handling.
