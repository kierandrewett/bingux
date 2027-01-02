# Surface: greetd greeter

The login screen of an image that starts its sessions through greetd without the session manager (bsm). It is the Gnoblin plugin
`shell/plugins/greetd-greeter` (crate `bingux-shell-greetd-greeter`), the port of `GreeterShell.qml`, `GreeterScreen.qml`,
`GreeterAuthentication.qml` and `GreeterCatalog.qml` of the Quickshell shell (file and line numbers cited in the sources are those
of the last revision that had them). The greeter of an image with bsm is a separate surface (`design/surfaces/greeter.md`).

## Why a plugin

greetd starts `bingux-greeter-session` as the unprivileged greeter account. The script starts the compositor, `gnoblin --config
<file>`, with the session file `gnoblin/greeter.kdl` (installed as `share/bingux/greeter/gnoblin.kdl`). The greeter is one of that
compositor's plugins, so it shares the compositor's process with the top bar and the Control Centre, and it draws with bingux-ui
like the other plugins of `shell/`. The pinned Gnoblin has no `gnoblin --greeter`: the session file switches off the bundled
plugins that would answer the same keys or draw over the card (`overview`, `launcher`, `lock-screen`, `notification-toasts`,
`window-switcher`, `window-frames`, `window-menu`, `alerts`).

## Session file

| Block            | Holds                                                                                                                                                                               |
| ---------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `wallpaper`      | The colour under the card until the account's picture is drawn. `bingux-greeter-session` generates a file that includes the packaged one and names the remembered account's picture |
| `autostart`      | `bingux-statusd`, which publishes the keyboard layouts the bar shows                                                                                                                |
| `top-bar`        | `context "greeter"`: clock, network, volume, Bluetooth and the controls pill live; search and the bell dimmed; no tray                                                              |
| `control-centre` | `context "greeter"`: volume and microphone, battery, Power options, network, Do Not Disturb, power mode                                                                             |
| `greetd-greeter` | `socket` (greetd's, default `$GREETD_SOCK`) and `session-program` (default `bingux-session`)                                                                                        |

## Surfaces

- **Backdrop**, one per output, `bingux-greeter-backdrop`, bottom band, anchored to all four edges, no input: the tint, the
  account's wallpaper (its blurred copy, `wallpaper-blur` beside it, when there is one) and a black scrim at 0.18.
- **Card**, one, `bingux-greeter`, on the primary output (else the first enabled one): the compact kiosk card, 420 wide or the
  display less 40, 4% of the height below the middle, whatever the bar reserves. It takes the keyboard. It is 360 high on the login
  page and 324 on the account and session pages: their footer row has no button, so it is 0 high, and its gap stays. The surface
  follows the page and stays centred.

## Pages of the card

| Page     | Shows                                                                       |
| -------- | --------------------------------------------------------------------------- |
| Login    | the account (picture and name), its prompt, the session link, "Switch user" |
| Accounts | the accounts and "Other…"                                                   |
| Sessions | the `wayland-sessions` entries                                              |

The login page's rows share the 232 px body as the QML's `ColumnLayout` does: no row fills the height, so each row's share is its
height times (232 less the gaps) over the sum of the heights, the row sits in the middle of its share and the 8 px gaps stay between
the shares (avatar 72, status 16 or 18 while the ring turns, field 36, links 28 or 0). The card's title is centred in its 36 px row.
The bar draws no tooltips here: the kiosk's bar has none.

Pages slide as a `KioskPageStack` does; Escape and the back control return to the page that opened this one. A refused password
shakes the field and shows greetd's message (greetd's `pam_authenticate failed` is shown as "Authentication failed").

The password field's text is the person's while they type and the greeter's when it takes or empties it. Each change of the field is
reported to the greeter (`Msg::Response`); each time the greeter itself empties it (the answer taken at Return, the field cleared for
a new question) it counts the change in `response_reset`, and the field shows the greeter's text again for each new count. Typing
and Return that reach the plugin in one turn leave the greeter's text as empty as it was, so without the count the field would keep
the dots of a refused password and the next answer would be added to them.

## Conversation with greetd

greetd's IPC (a native-endian `u32` length and JSON) is spoken on two workers (`link.rs`): the reader and the writer. The plugin
thread never waits on the socket or on a program; each worker queues what it saw and wakes the shell. `auth.rs` is the
conversation as one value with no socket: every request has its place in a queue of expected answers, so the answer to a cancelled
conversation is dropped, not taken for the start of the next one.

Sign-in: `create_session` for the account, each `auth_message` becomes a prompt (`visible`, `secret`) or a line of text (`info`,
`error`), the answer goes out as `post_auth_message_response`, `success` makes the session ready. When the exit pause (360 ms, a wait with no motion; none
under reduced motion or a flat renderer) is over and the choice is written, `start_session` goes out with the chosen session's
command and environment. When greetd accepts it, the greeter's own session ends with the compositor's `gnoblin.session` `logout`,
which lets greetd start the person's session.

`bingux-session` (`users`, `sessions`, `recall`, `biometrics`, `remember`) runs on workers too (`commands.rs`); the program is the
block's `session-program`, so a test names a stand-in. The old Lua session's `animation = "none"` for the greeter layer has no counterpart: the card and the backdrop draw their own first frame, and the compositor's map animation for plugin surfaces was not measured.

## Tests

- Unit tests in each module (`greetd`, `auth`, `catalog`, `greeter`, `link`, `commands`).
- `tests/contract.rs`: the plugin over a stand-in greetd on a real socket.
- `tests/pages.rs`: each page drawn on both renderers.
- `tests/desktop/session/test_greetd_greeter.py`: the whole session under `gnoblin --config` with a stand-in greetd, real pointer and
  keyboard input, on both renderers. A session starts a test only once the card's title and the bar's clock are on screen: a shell
  root draws nothing until the font warm-up ends (seconds on a loaded machine), and a baseline taken before that is a black frame.
