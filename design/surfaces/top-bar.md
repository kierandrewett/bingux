# Top bar

The plugin `shell/plugins/top-bar` is the always-visible bar of the desktop and the popups it owns. It ports `shell.qml`
(the `topBar` window, lines 718-1360), `Pill`, `Bar*`, `Tray`, `SystemIndicators`, `StatusIndicator`,
`NotificationIndicator`, `PrivacyIndicators`, `RecordingIndicator`, `ActivityIndicator`, `SystemMetrics`, `MetricGraph`,
`InputSourceSelector`, `BarTooltip`, `CalendarPopup` and its parts. The spec the port is checked against lists every number
with its QML line; this page records what the port does, how it is wired, and what is blocked.

Status of the port: see "Done and not done" at the end.

## Surface

| Fact | Value | QML |
| --- | --- | --- |
| Node | `bingux-top-bar`, band `top`, anchored top, left, right, 32 px high | `shell.qml:1080-1090` |
| Reserved room | 32 px at the top edge | `:1080` |
| Output | the primary output only | `design/shell.md`, "Decisions" |
| Fill | `DeskPaint::Bar` (translucent), 1 px `BarDivider` on its bottom edge | `:1093-1114` |
| Blur | a node effect of the host | `:1099` |

Layout: search at the left edge (48 px), the clock pill centred on the bar width, the right zone right-aligned with 2 px
between controls: recording, tray, privacy, metrics, keyboard, More, controls pill, bell. The right zone's budget is
`(bar width - clock width) / 2 - 8`; when it does not fit, the tray and then the metrics pill move into More until the rest
and the More button fit (`crates`: `layout::plan`, tested).

## Data

| Value | Source |
| --- | --- |
| Time | the plugin's clock, read just after each minute (every second with `clock-seconds`) |
| Battery | Gnoblin `Power` |
| Volume, microphone mute, microphone apps | Gnoblin `Audio` |
| Microphone and camera in use | Gnoblin `Privacy` |
| Network, Bluetooth, VPN, night light, power profile | `bingux-system` |
| Tray | `bingux-sni` |
| CPU, memory, rates, history, processes | the `bingux-statusd` metrics feed |
| Calendar events | `org.gnome.Shell.CalendarServer` over D-Bus |
| Unread count, archive pulse | plugin events from the notifications plugin |

## Plugin events

The contract is in `design/shell.md`. The bar emits `bingux.panel.request` for the search, notification history and Control
Centre panels (their owners open them under the control's rectangle), and listens to `bingux.panel.opened` and `closed` to
show the selected look of its controls, to `bingux.notifications.count` for the bell and to `bingux.notifications.archived`
for the badge pulse.

| Event | From | Arguments |
| --- | --- | --- |
| `bingux.panel.request` | the bar | panel, action, x, y, width, height, output |
| `bingux.panel.opened` | the plugin whose panel opened | panel |
| `bingux.panel.closed` | the plugin whose panel closed | panel |
| `bingux.notifications.count` | notifications | count |
| `bingux.notifications.archived` | notifications | none |

## Configuration

```kdl
top-bar {
    path "/path/to/bingux-shell-top-bar"
    clock-seconds false     // desktop.clockSeconds
    metrics true            // desktop.metrics
    monitors "cpu" "memory" // monitors.ini
}
```

The environment variables `BINGUX_REDUCED_MOTION`, `BINGUX_SOFTWARE_RENDERING` and `BINGUX_CONTINUING` are read as the QML
reads them. Custom layouts (`desktop.layout`), widget options, spacers, panel widgets and extension widgets are not ported:
the layout is the default one.

## Blocked on Gnoblin

- Listing and switching keyboard layouts needs the seat's input sources, which the pinned SDK lacks. The selector is hidden
  while there are none. The layout names are to be derived from the XKB registry in the plugin.
- Screen sharing, recordings by other applications and location need a capture list the SDK lacks. Their indicators and
  stop actions are not drawn.

## Done and not done

Done: the pure logic of the bar (overflow plan, popup placement, configuration, clock, metrics wording, tooltip timing) with
unit tests, the status marks, metric graph and pill extensions in `bingux-ui`, and a first bar root.

Not done: tooltips on the host's free card, data sources, every popup (calendar, keyboard menu, overflow, tray menus,
metrics), session scenarios, parity, QML removal.
