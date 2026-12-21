# Surface: notifications

The notification toasts, the history centre the bell opens, and the `org.freedesktop.Notifications` server role. It is the
Gnoblin plugin `shell/plugins/notifications`; it replaces `NotificationState.qml`, `NotificationStack.qml`,
`NotificationSurface.qml`, `NotificationHistoryPopup.qml`, `NotificationHistory.js`, `ShellNotifications.qml` and
`shell_notify.py` of the Quickshell shell (file and line numbers are from the last revision that had them, `b465a112`).
The bell and its badge belong to the top bar (`bingux.notifications.count` and `.archived` below); the Dock menu's
notification cards are the dock's.

## Who owns the bus name

| QML                                                                                   | Plugin                                                                                                                    |
| ------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------- |
| The shell was the server (`NotificationServer`, `NotificationState.qml:587-600`)      | Gnoblin's services role holds `org.freedesktop.Notifications`; the plugin calls `Notifications.serve` and so is its UI    |
| Capabilities: actions, image, persistence; no markup, hyperlinks, body images, reply  | `ServerOptions`: `actions`, `icon_static`, `persistence`. Markup, hyperlinks, body images and inline reply are off        |
| `keepOnReload`                                                                        | The name stays with the services role across a reload or crash of the plugin, and open notifications are listed again     |
| Another daemon holding the name                                                       | `serve` fails `busy`; the plugin logs it and shows nothing                                                                |

Shell messages (`ShellNotifications.send`, `shell_notify.py`) were ordinary notifications from the app name "Bingux" posted
on the bus, so they need no path of their own and the helper is not part of the plugin.

## Surfaces

- **A toast** is a *free card* of the host (`PopupSpec::free`): its own buffer node at the overlay band, tight to the card
  (384 px wide), over the desktop with no click catcher, so a click beside it reaches the window beneath. It takes no
  keyboard. Its corners (16), the two 1 px outlines and its shadow (0.22 black, 3 px down) are node effects.
  Position: right edge 12 px from the primary output's edge, the first toast's top at 40 px (`Theme.barHeight + gap`),
  newer toasts above older ones, 8 px apart (`NotificationSurface.qml:89-105`).
- **The history centre** is one modal popup, 408 px wide (the 384 px column and a 12 px gutter each side for the card
  shadows), whose top is 32 px, at the right edge of the primary output. It holds the list and the "Clear all" button.
  Outside click and Escape close it. It draws no panel of its own (`surfaceVisible: false`).
- The QML drew both in one full-output overlay layer with an input mask; one surface per card keeps the pointer's reach to
  the cards.
- The output is the one the top bar is on (`Dock { screen: topBar.screen }`), the primary output.

## Toast behaviour

| Fact                    | QML                                                                                                | Plugin                                                                                     |
| ----------------------- | -------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------ |
| How long a toast stays  | `round(clamp(max(1500 + max(300 per word, 60 per character), requested), 4 s, 20 s))`; 0 stays   | the same (`model::timeout_for`); see "Differences" for what the service cuts short         |
| Hover, press, swipe     | pause the clock, which continues from what was left                                                 | the same (`Model::set_paused`)                                                              |
| Expiry                  | the toast slides out and the card stays in the history                                              | the same                                                                                    |
| Do Not Disturb          | turning it on archives every toast; new ones go straight to the history; urgency is not exempt     | the same (`org.gnome.desktop.notifications show-banners`, inverted, read by `gsettings monitor`) |
| Leaving the history     | every toast is archived                                                                             | the same                                                                                    |
| Sent again under its id | the card keeps its key and time, shows again, the clock restarts                                    | the same                                                                                    |
| Close button, swipe     | toast: archive. History: remove and tell the sender                                                 | the same; swipe passes 48 px                                                                |
| Text limits             | app name 128, summary 256, body 2048 characters, control characters become spaces; 8 buttons       | the same (`model::bounded`, `project_actions`)                                              |

## Motion

| What                          | Property        | From → to                   | Duration | Curve      | QML                              |
| ----------------------------- | --------------- | --------------------------- | -------- | ---------- | -------------------------------- |
| Toast slides in               | node `x`        | right edge + 396 → its place | 420 ms   | OutCubic   | `NotificationStack.qml` entrance |
| Toast fades in                | node `opacity`  | 0.65 → 1                    | 420 ms   | OutCubic   | the same                         |
| Toast leaves                  | node `x`        | its place → + 396           | 420 ms   | OutCubic   | `dismissAnimated`                |
| The others re-flow            | node `y`        | old → new                   | 260 ms   | OutCubic   | `groupMotion`                    |
| A swipe that is not far enough | node `x`       | offset → its place          | 420 ms   | OutCubic   | `snapBack`                       |
| History opens                 | node `x`        | + 396 → its place           | 300 ms   | InOutCubic | `NotificationHistoryPopup.qml:29-36` |
| History fades in              | node `opacity`  | 0 → 1                       | 160 ms   | OutCubic   | `ShellPopup.qml:141-157`         |
| History closes                | `x`, `opacity`  | → + 396, → 0                | 300 ms   | InOutCubic, InCubic | `:24-28`                |

Under reduced motion (`BINGUX_REDUCED_MOTION=1`, the compositor's setting, or a renderer with no programs) there is no motion
and the flat palette is used.

## Talking to the other plugins (`design/shell.md`)

The history is opened by the bar's bell. The bar emits the event `bingux.panel.request` (`"notifications"`, `toggle`, the
bell's rectangle and the output); the plugin answers with `bingux.panel.opened` and `.closed` (`"notifications"`), and tells
the bar what to show with `bingux.notifications.count` (the badge) and `bingux.notifications.archived` (the badge's echo).
It exports `notifications::history [toggle|open|close|status]` and `notifications::dnd [on|off|toggle|status]` (the QML's
`shell notifications`, `shell panel notifications`, `shell notificationStatus`, `shell dnd`), which a `shortcuts` block can
call.

## Persistence

`$XDG_STATE_HOME/bingux/notifications/history.json`, written atomically on every change, same schema as the QML's
(`{version: 1, entries: [{key, session, sourceId, receivedAt, appName, desktopEntry, appIcon, summary, body, image}]}`).
Cards restored after a restart have no buttons. Pictures are saved when the notification arrives (the QML grabbed the
rendered preview 150 ms after it loaded).

## Differences from the QML, and what blocks them

| Behaviour                                                                  | Why                                                                                                                             |
| -------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------- |
| A toast cannot outlast its notification's expiry in the service: the service closes a notification at the sender's timeout or 5 s and tells the sender. The plugin keeps the toast for its own time and the card in the history, but drops the buttons (they could not be sent). | Gnoblin's notification agent owns expiry (`expire_ms`); there is no plugin-owned expiry. Blocked on that API.                    |
| Hover cannot keep the sender's notification open past the service's expiry; only the toast stays.     | The same.                                                                                                                       |
| A critical notification with the default timeout stays only until the sender closes it; the plugin treats it like any other for the toast clock (the QML did not treat urgency specially). | By the QML's own rules.                                                                                                         |
| After 2 minutes away (AFK) a toast does not become persistent.            | No idle API in the SDK (`design/system-services.md` lists Gnoblin `idle` as the source; it is not there yet). Blocked.          |
| A card with no default action does not raise a window or launch the application. | Needs window lookup by app id and `launch-application.py`; not available to a program plugin. Blocked.                          |
| Toasts that do not fit under 52 px from the bottom are not scrolled.      | Not ported; they would need a scrolling card layer. Not blocked.                                                                |
| The history list does not scroll when it is taller than 80 % of the output. | Not ported. Not blocked.                                                                                                        |
| The stack's drag reveals the next card, with a counter roll.             | Not ported: the stack is drawn collapsed or expanded, with the group toggle's count as plain text.                              |
| The Dock menu's notification cards, the dock icon badge.                  | They belong to the dock.                                                                                                        |
| The sidebar's inset, the capture tool's suspension, and the lock screen.  | Need the sidebar and capture plugins' state; not available yet.                                                                 |
| A toast sliding in from beyond the right edge shows on the next output when there is one at the right. | The QML clipped to its layer; a free card is not clipped.                                                                       |
