# The bsm greeter

The bsm greeter is one program (`bingux-bsm-greeter`, `shell/greeter`, drawn with
bingux-ui) that bsm shows at boot, after a
logout, while a session is starting and whenever a session is locked. It is
the login screen and the lock screen in one, and it is not Gnoblin: it runs as
the restricted `bingux-greeter` account, connects to bsm's greeter socket as a
layer-shell client (`bingux_ui::layer_surface`) and talks to bsm over the control socket. It never loads
anything a user supplied. The surface is specified in
[`design/surfaces/greeter.md`](../../design/surfaces/greeter.md).

bsm owns everything outside the greeter's own pixels. When a new session is
ready, bsm fades it in over the greeter. When a locked session is unlocked,
bsm slides the whole greeter up and off the screen. The greeter itself never
animates those hand-overs: after a correct password it shows a quiet
"Signing in" state and keeps its last frame until bsm covers or moves it. See
[the architecture record](architecture.md) for the transitions and the
control protocol (`bsm/proto/src/control.rs`).

The greeter is opt-in with bsm. The standalone lock screen (`ext-session-lock`,
PAM) and the greetd login screen are unchanged; see [locking](../locking.md)
and [the login screen](../login-screen.md).

## What it shows

### Login

At boot the greeter shows the account bsm names as selected, normally the last
one used: its wallpaper, picture, display name, the clock, a password field, a
switch-user button and the power and network controls.

![The bsm login screen](../images/bsm-greeter-login.webp)

A rejected password shakes the field, shows the reason in red and starts the
next attempt at once. Whatever PAM asks next appears as the field's label:
`Password`, `One-time code` and so on. Secret answers are never echoed; a
visible prompt (such as a code) is.

![A rejected password](../images/bsm-greeter-wrong-password.webp)

### Choosing an account

Switch user opens the account list from the bottom edge. Each row states the
real state of that account's session, as bsm reports it:

| Label             | Meaning                                          |
| ----------------- | ------------------------------------------------ |
| `Not signed in`   | No session. Signing in starts a new one.         |
| `Starting`        | A session is starting. It cannot be chosen yet.  |
| `Running, locked` | A session is running. Signing in resumes it.     |
| `Running`         | The session is the foreground one.               |
| `Unavailable`     | The account cannot sign in. The row is disabled. |

![The account list](../images/bsm-greeter-accounts.webp)

Choosing a row changes only what the greeter shows: the wallpaper cross-fades,
the accent, clock format and colour scheme follow the account, and the field
and any half-typed answer are cleared. It never starts or reveals a session.
The next password prompt is for the chosen account. With accounts but none
selected, the list is the whole screen.

### Locked

When a session is locked, the same greeter shows that session owner's unlock
form. The account list is not shown by default; a small `Switch user` handle
at the bottom edge opens it, and so does swiping up from the bottom edge.

![The locked screen](../images/bsm-greeter-locked.webp)

The list shows every account with its session state. Choosing another account
shows that account's sign-in form; `Back to <name>` returns to the session
owner.

![Switching user from the locked screen](../images/bsm-greeter-locked-accounts.webp)

### Starting a session

After a correct password for an account with no session, the greeter stays on
screen and shows the startup progress that bsm reports. The bar shows the
weighted fraction of the stages that have actually been reached
(`bsm/proto/src/progress.rs`); a stage that counts outputs or
surfaces shows `n of m`. The fill eases between those confirmed values and
never moves on its own.

While the stage in progress has no counts, the fill holds still and a soft
pulse at its leading edge shows that work is going on. That pulse is an
activity cue, not progress.

![Waiting for bsm to report the first stage](../images/bsm-greeter-progress-start.webp)
![Preparing displays, 1 of 2](../images/bsm-greeter-progress-45.webp)
![Waiting for the first frame, 1 of 2](../images/bsm-greeter-progress-87.webp)

If a stage fails, the bar stops and turns red, and the greeter says what
failed. `Retry` signs in again (bsm asks for the password again; nothing is
kept), `Back to accounts` returns to the account list and the power button
opens the power menu.

![A failed launch](../images/bsm-greeter-failure.webp)

An account whose session is already running is resumed, not started, so it
shows no progress bar. After the password the greeter shows `Signing in...`
until bsm moves it away.

![Signing in](../images/bsm-greeter-signing-in.webp)

### Power and network

The power button opens Suspend, Restart and Shut Down. Restart and Shut Down
ask for confirmation. The greeter only sends the request; bsm decides whether
the greeter may do it and the screen shows bsm's answer: `Restarting...`, a
`Cancel` button while the request can still be cancelled, or the reason it was
refused.

![The power menu](../images/bsm-greeter-power.webp)

The network icon next to it is read-only: wired, Wi-Fi or offline, from
NetworkManager's `nmcli`. It is hidden when NetworkManager is not installed.
The greeter cannot join a network.

## Keyboard, pointer, touch and accessibility

- Tab moves between the field, Switch user, the network status and the power
  button. Return activates a focused button.
- In the account list: Up, Down, Home and End move, Return or Space chooses,
  Escape closes. The list opens with the current account selected.
- Mouse and touch: tap a row to choose, tap outside the list or drag its
  handle down to close it, flick a long list. On the locked screen, swipe up
  from the bottom edge to open the list.
- Rows carry their state in their accessible name (for example `Alex Morgan,
Running, locked`). The status line, progress bar (with its percentage and
  failure message), clock and network icon are exposed to assistive
  technology.
- Reduced motion (the account's published setting, bsm's global one, or
  `BINGUX_REDUCED_MOTION`) collapses every greeter animation to one frame. On
  software rendering the blur is replaced by flat tints, as on the lock screen.

## What the greeter trusts

- Appearance fields come from bsm and are validated: the colour scheme must be
  `dark` or `light`, the accent must be `#rrggbb`, the clock `12h` or `24h`.
  Anything else falls back to the default. Nothing is evaluated.
- Wallpapers and pictures are loaded only from the greeter cache directory
  (`/var/lib/bingux/greeter`; `BSM_GREETER_CACHE` overrides it for testing).
  A path outside it, with `..`, or for an account that opted out of personal
  images shows the neutral tint instead.
- A message that does not belong to the current account, request, challenge or
  launch is dropped: snapshots older than the one shown, prompts and results
  of another conversation, progress of another launch. Broken or oversized
  lines are dropped.
- An answer leaves the field once, inside `auth_response`. The greeter keeps no
  copy and never logs one.
- If bsm goes away, the greeter clears the form, shows `Waiting for the session
manager` and reconnects. bsm keeps every desktop covered meanwhile.

## What it sends

| When                                            | Message                                             |
| ----------------------------------------------- | --------------------------------------------------- |
| connected                                       | `hello` with the protocol version                   |
| an account is chosen                            | `select_user` (appearance only)                     |
| bsm confirms the selection, or the screen opens | `begin_auth` with the intent below                  |
| an account changes during a conversation        | `cancel_auth` for the old challenge                 |
| a password or code is entered                   | `auth_response`                                     |
| the power menu                                  | `power`; `cancel_operation` while it is cancellable |

The intent of `begin_auth` is `unlock` for the session owner on the locked
screen, `switch` for any other account on the locked screen or for an account
that already has a session, and `login` otherwise. An account that is
`starting` or `unavailable` gets no conversation.

## Components

The greeter draws with `bingux_ui::desktop` components. The lock screen is built from the same session components
(`session_screen`, `session_card`, `session_field`, `session_clock`, `session_avatar`, `session_link`, `session_scrim`), and the
greeter adds `greeter_screen`, `account_sheet` (the account list), `power_panel`, `session_progress` (startup progress and the
failure actions), `session_button`, `session_network_pill` and `session_gesture` (the swipe and the handle of the locked screen).
`shell/greeter/src/` holds what only the greeter has: `machine.rs` (the conversation with bsm), `model.rs` (what it knows),
`link.rs` (the control socket), `progress.rs`, `network.rs` and `app.rs` (the view and the state file).

Not changed on purpose: one latent fault of the old lock screen is fixed on
the way. With a 12 hour clock it showed `15:45` because Qt's `h` field is a
12 hour field only next to an AM/PM marker; the clock now shows `3:45`.

## Running it

An installed system runs `bingux-bsm-greeter` (from `scripts/bingux-bsm-greeter`),
which execs `libexec/bingux/bingux-bsm-greeter`. bsm-helper starts it as the greeter account with
`WAYLAND_DISPLAY` set to bsm's greeter socket and `BSM_CONTROL_SOCKET` to the
control socket.

### Trying it without bsm

`tests/bsm-fake-control.py` is a small server that speaks the real control
protocol. It serves four accounts, a password (`secret`), a one-time code for
Sam (`123456`), scripted startup progress, power operations and failures, and
generates wallpapers and a picture to show.

The greeter covers the screen with exclusive keyboard focus, so do not run it
on your own desktop. Run it in a window instead, with a nested compositor:

```sh
WLR_BACKENDS=wayland sway          # a window on your desktop
# in a terminal inside that window:
mkdir -p /tmp/bsm-fake
python3 tests/bsm-fake-control.py --socket /tmp/bsm-fake/control.sock \
    --driver /tmp/bsm-fake/driver.sock --assets /tmp/bsm-fake/assets \
    --mode login --auto &
BSM_CONTROL_SOCKET=/tmp/bsm-fake/control.sock BSM_GREETER_CACHE=/tmp/bsm-fake/assets \
    target/release/bingux-bsm-greeter
```

`--auto` moves the startup progress on a short timer after a login; without it
the stages move only when the driver socket says so (`reach`, `count`, `fail`,
`mode`, `drop`; see the script's header). `--mode unlock` starts on the locked
screen of Alex's session, `--no-pictures` shows the opt-out look and
`--deny-power` makes bsm refuse power requests.

### Tests

- `tests/bsm-greeter-session.py` runs the greeter against the fake server in
  headless Sway with a virtual pointer and keyboard and saves a screenshot of
  every scenario: sign-in, wrong password, faillock text, busy, account switch,
  power menu, refused power request, locked-screen unlock, reconnect, no
  selection, a second output, reduced motion and scale 2. It checks what the
  greeter sent, what it drew, and that no secret reaches its output or the
  server's log. It needs sway, grim and wtype; the box that ran it has no GPU,
  so sway draws with pixman and the greeter with its software look
  (`BSM_GREETER_RENDER=gpu` asks for the glass look, with blur and motion).
- `tests/bsm-greeter-progress.test.py` keeps the greeter's progress block to
  `bsm-proto`'s stage table.
- `tests/shell-archive.py` also runs the installed wrapper from a staged
  install.

### The real VM

`tests/bsm-greeter-vm.py` boots the live ISO with bsm and two displays, puts the current `bingux-bsm-greeter` into the guest
(nothing else changes), and drives the real greeter with real input only: QEMU key events and the absolute USB tablet. It does
not use `bsmctl select-user` to move the greeter. It checks, with screenshots in `distro/out/bsm-test/greeter-real/`:

- the Switch user button opens the account list on the login screen, which shows both accounts as `Not signed in`;
- choosing the other account changes the avatar, name and tint, starts a conversation for it, and reveals nothing (no
  foreground session);
- signing in as the first account with the keyboard (real PAM, real hosted session) and the reveal;
- after `bsmctl lock`: the unlock form of the owner with the `Switch user` handle; clicking the handle opens the list with the
  owner as `Running, locked` and the other account as `Not signed in`; a swipe up from the bottom edge opens it too; dragging
  its handle down closes it; choosing the other account changes the screen and reveals nothing.

All 22 of its checks passed with the Quickshell greeter that `bingux-bsm-greeter` replaced. It has not run with the bingux-ui
greeter yet: the checks above ran there in headless Sway (`tests/bsm-greeter-session.py`), against the fake server, not in the
VM. The greeter writes its non-secret state to `$XDG_RUNTIME_DIR/bsm-greeter-state.json` (booleans, ids and phases, never a
name, prompt or answer) so a harness can see why a control is shown or hidden.

The VM shows the same wallpaper tint for both accounts: bsm only has a published wallpaper for accounts that have signed in and
exported one, and neither test account had.

### Not covered

Touch input has not been driven anywhere, and the glass look (`BSM_GREETER_RENDER=gpu`) has not run on a GPU: the box that ran
the session test has none, so sway used pixman and the greeter its software look.
