# Surface: notifications

The notification toasts, the history centre the bell opens, and the `org.freedesktop.Notifications` server role. It is the
Gnoblin plugin `shell/plugins/notifications`; it replaces `NotificationState.qml`, `NotificationStack.qml`,
`NotificationSurface.qml`, `NotificationHistoryPopup.qml`, `NotificationHistory.js`, `ShellNotifications.qml` and
`shell_notify.py` of the Quickshell shell (file and line numbers are from the last revision that had them, `b465a112`).
The bell and its badge belong to the top bar (`bingux.notifications.count` and `.archived` below); the Dock menu's
notification cards are the dock's.

## Who owns the bus name

| QML                                                                                  | Plugin                                                                                                                 |
| ------------------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------- |
| The shell was the server (`NotificationServer`, `NotificationState.qml:587-600`)     | Gnoblin's services role holds `org.freedesktop.Notifications`; the plugin calls `Notifications.serve` and so is its UI |
| Capabilities: actions, image, persistence; no markup, hyperlinks, body images, reply | `ServerOptions`: `actions`, `icon_static`, `persistence`. Markup, hyperlinks, body images and inline reply are off     |
| `keepOnReload`                                                                       | The name stays with the services role across a reload or crash of the plugin, and open notifications are listed again  |
| Another daemon holding the name                                                      | `serve` fails `busy`; the plugin logs it and shows nothing                                                             |

Shell messages (`ShellNotifications.send`, `shell_notify.py`) were ordinary notifications from the app name "Bingux" posted
on the bus, so they need no path of their own and the helper is not part of the plugin.

## Surfaces

- **A toast** is a _free card_ of the host (`PopupSpec::free`): its own buffer node at the overlay band, tight to the card
  (384 px wide), over the desktop with no click catcher, so a click beside it reaches the window beneath. It takes no
  keyboard. Its corners (16), the two 1 px outlines and its shadow (`NOTIFICATION_SHADOW`: one Gaussian layer, 0.45 black, 3 px
  down, fitted to the QML's capture; see `style/desktop.rs`) are node effects.
  Position: right edge 12 px from the primary output's edge, the first toast's top at 40 px (`Theme.barHeight + gap`),
  newer toasts above older ones, 8 px apart (`NotificationSurface.qml:89-105`).
- **The history centre** is one modal popup, 408 px wide (the 384 px column and a 12 px gutter each side for the card
  shadows), whose top is 32 px, at the right edge of the primary output. It holds the list and the "Clear all" button.
  Outside click and Escape close it. It draws no panel of its own (`surfaceVisible: false`).
  The list stops growing at `min(0.8 * output - 40, output - dockSafeInset - 8 - 40 - 40)` (`NotificationHistoryPopup.listHeight`), with
  `dockSafeInset = max(104, the dock's edge)`: the dock publishes the edge (`bingux.dock.edge`, `design/surfaces/dock.md`) and the
  history follows it, also while it is open (`Hub::follow_dock`).
- The QML drew both in one full-output overlay layer with an input mask; one surface per card keeps the pointer's reach to
  the cards.
- The output is the one the top bar is on (`Dock { screen: topBar.screen }`), the primary output.

## Toast behaviour

| Fact                    | QML                                                                                            | Plugin                                                                                           |
| ----------------------- | ---------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------ |
| How long a toast stays  | `round(clamp(max(1500 + max(300 per word, 60 per character), requested), 4 s, 20 s))`; 0 stays | the same (`model::timeout_for`); see "Differences" for what the service cuts short               |
| Hover, press, swipe     | pause the clock, which continues from what was left                                            | the same (`Model::set_paused`)                                                                   |
| Expiry                  | the toast slides out and the card stays in the history                                         | the same                                                                                         |
| Do Not Disturb          | turning it on archives every toast; new ones go straight to the history; urgency is not exempt | the same (`org.gnome.desktop.notifications show-banners`, inverted, read by `gsettings monitor`) |
| Leaving the history     | every toast is archived                                                                        | the same                                                                                         |
| Sent again under its id | the card keeps its key and time, shows again, the clock restarts                               | the same                                                                                         |
| Close button, swipe     | toast: archive. History: remove and tell the sender                                            | the same; swipe passes 48 px                                                                     |
| Text limits             | app name 128, summary 256, body 2048 characters, control characters become spaces; 8 buttons   | the same (`model::bounded`, `project_actions`)                                                   |

## Motion

A toast's motion is the QML's, and every part of it can be interrupted: a motion that plays continues from where the card is
drawn when something else is asked of it (a timed write starts from the node's current value), and a press on a card that is
moving stops it there. The hub keeps where it asked the compositor to put a card (`motion::Shown`), since the compositor holds
the target as the node's value; that is where a press starts the swipe from.

| What                                | Property       | From → to                                  | Duration | Curve               | QML                                  |
| ----------------------------------- | -------------- | ------------------------------------------ | -------- | ------------------- | ------------------------------------ |
| Toast slides in                     | node `x`       | place + 396 → its place                    | 420 ms   | OutCubic            | `NotificationStack.qml` entrance     |
| Toast fades in                      | node `opacity` | 0.65 → 1                                   | 420 ms   | OutCubic            | the same                             |
| Toast leaves (expiry, archive)      | node `x`       | where it is drawn → place + swipe + 396    | 420 ms   | OutCubic            | `dismissAnimated`                    |
| Dismissed (close button, swipe)     | node `x`       | where it is drawn → place + swipe + 396    | 420 ms   | OutCubic            | `dismissAnimated`, `completeDismissal` |
| The others re-flow                  | node `y`       | old → new                                  | 260 ms   | OutCubic            | `groupMotion`                        |
| A press on a card that moves        | node `x`       | stops where it is drawn                    | at once  |                     | `interruptMotion`                    |
| A swipe that is not far enough      | node `x`       | where it is held → its place               | 420 ms   | OutCubic            | `snapBack`                           |
| History opens                       | node `x`       | + 396 → its place                          | 300 ms   | InOutCubic          | `NotificationHistoryPopup.qml:29-36` |
| History fades in                    | node `opacity` | 0 → 1                                      | 160 ms   | OutCubic            | `ShellPopup.qml:141-157`             |
| History closes                      | `x`, `opacity` | → + 396, → 0                               | 300 ms   | InOutCubic, InCubic | `:24-28`                             |

The entrance starts with the card's first picture (`PopupSpec::entrance`, played by the host as it plays a popup's motion): the
card is made 396 px right of its place, wholly outside its clip, and part transparent, so a card that takes a while to draw
still plays all of the slide. The cards under a new toast move once its height is known, so that they do not move twice.
A toast the user dismisses (the close button, a swipe past 48 px) slides out and is archived when it has gone, so the others
move up then, and a press on it before that takes the dismissal back. One the clock archives (expiry, Do Not Disturb, the
history opening) is archived at once and the others move up as it slides out. A press that ends with no swipe slides the card
back to its place from where it was held. The QML stops the fade at full opacity when a card is pressed or dismissed; here the
fade goes on from where it is, so that nothing jumps.

A notification that arrives while the primary output is not known (the session is still starting, or the output is being made
again) is a toast in the model all the same, and its card is made when an output comes (`Hub::outputs_changed`, also the place
where the toasts already on screen follow a changed right edge). Before, such a notification was only ever in the history.

Under reduced motion (`BINGUX_REDUCED_MOTION=1`, the compositor's setting, or a renderer with no programs) there is no motion
and the flat palette is used.

## Talking to the other plugins (`design/shell.md`)

The history is opened by the bar's bell. The bar emits the event `bingux.panel.request` (`"notifications"`, `toggle`, the
bell's rectangle and the output); the plugin answers with `bingux.panel.opened` and `.closed` (`"notifications"`), and tells
the bar what to show with `bingux.notifications.count` (the badge) and `bingux.notifications.archived` (the badge's echo).
It exports `notifications::history [toggle|open|close|status]` and `notifications::dnd [on|off|toggle|status]` (the QML's
`shell notifications`, `shell panel notifications`, `shell notificationStatus`, `shell dnd`), which a `shortcuts` block can
call. The dock's tile badges and menu cards read `NotificationState.allEntries` in the QML; here they read the export
`bingux.notifications.apps` (a JSON text with each sender's count and newest five cards) and hear `bingux.notifications.changed`
when it changes. `design/shell.md`, "Notifications", has the answer's shape.

## Persistence

`$XDG_STATE_HOME/bingux/notifications/history.json`, written atomically on every change, same schema as the QML's
(`{version: 1, entries: [{key, session, sourceId, receivedAt, appName, desktopEntry, appIcon, summary, body, image}]}`).
Cards restored after a restart have no buttons. Pictures are saved when the notification arrives (the QML grabbed the
rendered preview 150 ms after it loaded).

## Differences from the QML, and what blocks them

| Behaviour                                                                                                                                                                                                        | Why                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| A notification that the service expired keeps its card in the history but loses its buttons, and hover cannot keep the sender's notification open past the service's expiry (only the toast stays).              | Blocked: Gnoblin's agent owns expiry and the plugin cannot turn it off. Evidence in the SDK at the pinned revision: `crates/gnoblin-services-abi/schema/notifications.toml:345-346` ("The agent closes it as `expired` when the time is over, whether a plugin is attached or not"); `crates/gnoblin-service-notifications/src/model.rs:264-268` sets the deadline from the sender's timeout (5 s default, `DEFAULT_EXPIRE` at `:11`); `agent.rs:80-83` expires on the deadline; the `persistence` capability (`model.rs:31`, `agent.rs:33`) only advertises, and `notification` has no method that extends a deadline (`notifications.toml`: `image`, `invoke`, `dismiss`, `reply`). `invoke` on a closed notification fails `not_found`. |
| A button that runs an action removes the card unless the notification is resident.                                                                                                                               | Gnoblin's agent closes a non-resident notification after its action (the specification's rule) and the plugin removes every card that is closed for a reason other than expiry, as the QML did on any close. The QML's server left the card open for the sender to close.                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| A critical notification with the default timeout stays only until the sender closes it; the plugin treats it like any other for the toast clock.                                                                 | The QML did not treat urgency specially.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| The history list's wheel is the tree's scroll view with its step scaled to 160 px per notch, not a 110 ms OutCubic animation; its scrollbar is the shell's standard one.                                         | Not ported exactly; the list scrolls and clips.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| A card drag reveals the card under the head, moves the cards behind it up a step and rolls the count, but the revealed card keeps the head's height (the QML lerps it to its natural height for a group of two). | Not ported.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| The bottom 64 px fade of a scrolling list or toast column is not drawn.                                                                                                                                          | The node API has no mask or gradient effect; it would need a per-frame alpha ramp on each card's picture. Not ported.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| A failed launch posts no "Could not open ..." notification with Retry; it is logged.                                                                                                                             | `launch-application.py --notify-errors` stays with the QML shell until it is removed. Not ported.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| The Dock menu's notification cards, the dock icon badge.                                                                                                                                                         | They belong to the dock, which reads this plugin's per-app export (`bingux.notifications.apps`, `design/shell.md`).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| The sidebar's inset, the capture tool's suspension, and the lock screen.                                                                                                                                         | Need the sidebar and capture plugins' state; not available yet.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |

Ported since the first version, because the SDK has them: the AFK persistent toast (`gnoblin.model` `idle`: `crates/gnoblin-core-abi/schema/idle.toml:83` `watch`, `:59` `is_idle`; `service.rs` `watch_away`, two minutes); a click on a card with no default action raises the application's window (`client.toml:402` `app_id`, `:726` `focus`, `:749` `raise`) or starts its desktop entry with `gio launch` plus launch feedback (`launches.toml:242` `begin`); scrolling of the toast column (viewport 396 px wide, `H - 52` tall, 160 px per notch over 110 ms) and of the history list; toasts cut to the column's viewport and to their output (`PopupSpec::clip`); the swipe of history cards and the drag reveal of the next card of a stack.

Which application a card is from (`apps.rs`, `Catalogue`) comes from the desktop entries of the session. They are read on a thread of their own (`service.rs` `read_entries`, started with the plugin), never on the plugin thread: a lookup answers from what was read, and one that finds nothing, or finds entries older than 30 s, starts a new read whose result the next lookup uses.

The QML notification code stays: the dock and the bar still use `NotificationState` and its neighbours, so it is removed with those ports.
