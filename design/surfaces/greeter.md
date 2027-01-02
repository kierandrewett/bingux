# Surface: greeter

The bsm greeter: what the session manager shows at boot, after logout, while a session starts and while a session is locked.
It is the login screen and the lock screen in one. It is the port of the Quickshell greeter (`BsmGreeterShell.qml`,
`BsmGreeterScreen.qml` and the `auth/` pieces it used), which is gone from the tree: the file and line numbers cited below are
those of the QML at the last commit that had it (`git log --diff-filter=D -- shell/bingux/BsmGreeterShell.qml`).

The greeter that greetd starts on an image without bsm is a separate surface: the `greetd-greeter` plugin (`design/surfaces/greetd-greeter.md`).

## Why the greeter is a program

It is a Wayland client of the session manager's compositor, not of the desktop's Gnoblin: no Gnoblin exists while nobody is
signed in. `shell/greeter` builds `bingux-bsm-greeter`, which draws with bingux-ui like the lock (`shell/lock`) and shares its
components. It runs as the unprivileged greeter account with no session bus, and it never talks to PAM: it sends `begin_auth`,
shows the prompts bsm relays from `bsm-helper`, and hands the typed answer to bsm in `auth_response`, once.

## Surfaces

One `zwlr_layer_shell_v1` overlay surface per output, namespace `bingux-bsm-greeter`, anchored to all four edges, exclusive
zone -1 (`bingux_ui::layer_surface`). The first output takes the keyboard exclusively and shows the whole screen; the others take
no keyboard and show the wallpaper, the clock, the avatar and the display name only. When the first output goes, the next is
promoted. A layer surface's popups are not composed by bsm, so the power panel and the account sheet are drawn inside the
surface.

At 1920 by 1080: the clock block starts at y 86 (`round(H * 0.08)`), the card is `min(W - 40, 480)` wide with its bottom at
y 972 (`round(H * 0.10)` margin), the field spans x 860 to 1060 and y 940 to 972. The card is anchored by its bottom edge, so a
spinner, the progress block or the retry link grows it upward. The power panel is 232 wide with its right margin 20 and
its bottom at y 1020; the account sheet is `min(W - 40, 440)` wide, as tall as its rows (60 each) up to `round(H * 0.62)`, centred
with its bottom margin `max(20, round(H * 0.04))`.

## Program structure

| File                           | Holds                                                                                                                       |
| ------------------------------ | --------------------------------------------------------------------------------------------------------------------------- |
| `shell/greeter/src/machine.rs` | The conversation: what each control message and each key does, the guards, and what the screen shows; pure and unit-tested. |
| `.../model.rs`                 | The snapshot bsm sends: accounts, selection, availability labels, the status line.                                          |
| `.../link.rs`                  | The control socket: lines of JSON in and out, reconnecting.                                                                 |
| `.../progress.rs`              | The stage table of the startup progress block, equal to `bsm/proto`'s.                                                      |
| `.../network.rs`               | The network indicator's state.                                                                                              |
| `.../app.rs`                   | The `LayerApp`: timers, keys, the views passed to `greeter_screen`.                                                         |

Styling is not held in the program: every colour, size and duration comes from `bingux_ui::desktop` (`greeter_screen`,
`account_sheet`, `power_panel`, `session_progress`, `session_button`, `session_network_pill`, `session_gesture`).

## Behaviour that differs from the Quickshell greeter

These are the defects the Quickshell greeter had; the port does what was intended.

- The bottom corner buttons (`Switch user`, `Back to <name>`, the power button) take pointer clicks on the locked screen: the
  swipe area is drawn under the corner rows.
- The text bsm sends is shown: the PAM message of a failed check, the text of an error prompt (faillock's "The account is
  locked ..."), and bsm's cooldown text after too many attempts. A result does not overwrite a prompt that explains it.
- A failure before the answer was sent does not start `begin_auth` again in a loop.
- A `Cancel` pill appears under the status line while a power operation is `requested`, `authorising` or `preparing`.
- A live change to "no account selected" keeps the account picker open, as a cold start does.
- The 12-hour suffix (`AM`, `PM`) is drawn whole.

## Appearance

The look follows the desktop's appearance: the glass look (blurred wallpaper under frosted surfaces) and the flat look
(`reduce_transparency`: tints only, no blur, no shadow). The flat look also turns motion off; with reduced motion every
duration is 0 and the spinner does not turn.

## Tests

- `shell/greeter` unit tests cover the conversation (`machine.rs`), the model and the stage table.
- `crates/ui/src/desktop/greeter_tests.rs` renders each component in both schemes at 1x and 2x.
- `tests/bsm-greeter-session.py` runs the program in a headless sway against `tests/bsm-fake-control.py` with a virtual
  pointer and keyboard: sign-in, wrong password, faillock text, busy, account switch, power menu, a refused power request,
  unlocking the locked screen, reconnect, "no selection", a second output, reduced motion and scale 2.
- `tests/bsm-greeter-progress.test.py` keeps the progress block to `bsm/proto`'s stage table.
