# Surface: session-lock

The lock screen: what covers every output while the session is locked, shows the date and time, the account, a status
line and a password field, and hands the session back after a successful check. It ports `LockShell.qml`, which hosts
`SessionScreen.qml` on one lock surface per output, with `LockAuthentication.qml` and the shared pieces in `auth/`
(`AuthScreen`, `AuthCard`, `AuthClock`, `BackgroundView`, `AuthTheme`, `UserAvatar`) and `SessionLink`, `SessionGlass`,
`SessionShadow`, `SessionOsd`.

File and line numbers are in `shell/bingux` before any removal. Abbreviations: SS `SessionScreen.qml`, LS `LockShell.qml`,
LA `LockAuthentication.qml`, AS `auth/AuthScreen.qml`, AC `auth/AuthCard.qml`, AK `auth/AuthClock.qml`, BV
`auth/BackgroundView.qml`, AT `auth/AuthTheme.qml`, UA `auth/UserAvatar.qml`, SL `SessionLink.qml`, SG `SessionGlass.qml`,
SSh `SessionShadow.qml`, SO `SessionOsd.qml`, SB `StatusBar.qml`, T `Theme.qml`.

## What is and is not the lock screen

- The Power options page (`SessionPower.qml`) is a page of the control centre, not part of the lock. It is ported with the
  control centre.
- `SessionRow` and `SessionSlider` are used by the greeter and the installer, not by the lock. The lock uses one
  `SessionLink`, the "Try again" link (AC:292).
- The bar's control-centre pill, clock pill and bell are inert on the lock: `SessionScreen` connects none of the
  `StatusBar` signals (SS:125-140). Only the keyboard-layout pill works. `docs/locking.md` says the controls widget opens
  a power menu; the code does not, and the port follows the code.
- Every output carries the prompt: `interactive` defaults to true (SS:32) and `LockShell` never sets it (LS:81-93). The
  comment at SS:31 is wrong.
- `AuthTheme.apply()` is never called on the lock (AT:56-62), so the lock is always the dark scheme with white ink, the
  locale's clock format and the system accent. Only the shell's reduced-motion setting reaches it. The system accent is
  live: `Theme.accent` follows `org.gnome.desktop.interface` `accent-color` through a `gsettings monitor` for as long as the
  lock runs (T:133-139,276-372; the lock is neither the greeter nor a kiosk), and `color-scheme` only decides how soft that
  accent is (T:293-295), never whether the lock is light. So an accent chosen while the screen is locked tints it at once. The
  port follows both keys the same way (`session_lock::run_following`) and keeps the white ink under every scheme.

## Why the lock is a program and not a plugin

Every other shell surface is a plugin loaded into the compositor. The lock is a separate program for three reasons that a plugin
cannot meet:

- It must outlive the plugin host: a locker that crashes leaves the session covered and locked, and another client may take the
  lock afterwards (`docs/guides/lock-screen.md` of Gnoblin). A lock drawn by a plugin would end with the host that loads it, and
  with it the lock's own guarantee that the session stays locked.
- The PAM conversation must not run on the compositor's plugin thread: `pam_authenticate` blocks on the stack (a fingerprint
  reader, a one-time code, the delay after refusals), and a blocked plugin call stalls every output.
- `ext-session-lock-v1` is a client protocol: the lock is taken by a Wayland client that creates one lock surface per output,
  and the compositor treats the client's death and the client's `unlock_and_destroy` as the only events that change the lock.
  A plugin has no such connection to make.

Apart from that it is drawn with bingux-ui like the plugins (`shell/lock` links the same components), so it is a second program
but not a second UI stack.

## Surfaces

One surface per output, covering it, made by the compositor's lock protocol. The compositor decides the size. Inside it the
QML stacks (SS and AS):

| Layer      | Rule                                                                           | Source      |
| ---------- | ------------------------------------------------------------------------------ | ----------- |
| Fill       | `Theme.background`: `#f5161616`, flat `#ff161616`; fully covered by the screen | LS:80, T:93 |
| Background | the picture or the tint, with the scrim over a picture                         | AS:253-271  |
| Clock      | top margin `round(height * 0.08)`, centred                                     | AS:284-306  |
| Card       | bottom margin `round(height * 0.10)`, centred, width `min(width - 40, 480)`    | AS:308-357  |
| Bar (z 20) | top, full width, 32 px high                                                    | SS:125-140  |
| OSD (z 25) | the OSD card centred on both axes                                              | SS:141-146  |

Bottom-corner rows exist (margins 20, spacing 4) and are empty on the lock (AS:359-387).

At 1920 by 1080: the clock block starts at y 86, the card ends at y 972 and the field spans x 860 to 1060, y 940 to 972.
The card is 169 px tall at rest: avatar 72, name and status lines 37, the 4 px top margin of the field, the field 32,
and three gaps of 8. After a failure the card grows upward to about 205 px, because its bottom stays at 972.

## Tokens

Spacing: `Theme.gap` 8, `padding` 12, `spaceSmall` 4, `paddingLarge` 20, `barHeight` 32, `fontSmall` 12, `iconSize` 16.
Palette (AT:34-41, ink is white because the lock is dark):

| Token               | Value                    | Use                            |
| ------------------- | ------------------------ | ------------------------------ |
| `ink`               | `#ffffff`                | clock, name, field text, icons |
| `inkMuted`          | `rgba(255,255,255,0.72)` | hint, placeholder              |
| `glass`             | `rgba(255,255,255,0.16)` | field tint                     |
| `glassOutline`      | `rgba(255,255,255,0.22)` | field outline                  |
| `glassOutlineFocus` | `rgba(255,255,255,0.60)` | focused field outline          |
| `danger`            | `#ff7b63`                | error status                   |
| `tintTop`           | accent darkened by 1.7   | background without a picture   |
| `tintBottom`        | accent darkened by 3.6   | background without a picture   |

Motion lengths (T:233-247) are 0 under reduced motion: `sessionEnterMotion` 420, `sessionExitMotion` 360, `motion` 120.
Reduced motion is `BINGUX_REDUCED_MOTION=1` or software rendering.

## Components

### Background (BV, AS:253-271)

- Picture: the user's wallpaper, cover-fitted (`PreserveAspectCrop`), decoded once with no cache, shown without a fade on
  the lock (`crossfade: false`). A missing or failed picture shows the tint.
- Tint: a vertical gradient from `tintTop` to `tintBottom`, always drawn under the picture.
- Scrim: only while a picture shows. A vertical gradient of black at 0.22 at the top, 0.04 in the middle and 0.42 at the
  bottom. Opacity 1, 0 while leaving, fading over `exitMotion`.
- Zoom of the picture layer only: 1.03 before `entered`, 1 after (over `enterMotion * 2`, OutCubic), 1.04 while leaving
  (over `exitMotion`, OutCubic).

### Clock (AK)

- A shadow wrapper (`padding` 40, blur 0.8, offset y 4, black at 0.4) that the flat look drops.
- Column with spacing 2, centred. Date: `ddd d MMM`, 20 px DemiBold, ink at 0.9. Time: 120 px Light, letter spacing -3, line
  height 0.85, ink. 24 hour clock `HH:mm`; 12 hour clock is the hour without a leading zero, with the period (`AM` or `PM`,
  32 px DemiBold, opacity 0.8) hanging off the right edge of the time at 8 px, on the time's baseline, while the time stays
  centred.
- Qt's `lineHeight: 0.85` shortens the time's box and leaves its glyphs where the full line puts them, so the digits'
  baseline is one font ascent (0.96875 of the size for Adwaita Sans) under the top of the box, 18 px lower than a label
  of the shortened line would put it. The port draws the label on the natural line and gives it a box of 0.85 of that
  line; the period's top is the difference of the two ascents under the box's top.
- 12 or 24 hour comes from the locale's short time format (AT:28). The clock updates on the minute.

### Avatar and name (AC:77-112, UA)

- The avatar is 72 px inside a shadow (`padding` 32, blur 0.9, offset y 6, black at 0.35). The picture is cropped to a circle;
  until it is ready, and when there is none, a monogram: the upper-case first letters of the first and last words of the
  name (one letter for one word) in white Medium, 36% of the size for two letters (letter spacing -1) and 42% for one, on a
  vertical gradient. The hue is `(sum over characters of hash * 31 + code) mod 360 / 360`, top `hsl(h, 0.42, 0.72)`, bottom
  `hsl(h, 0.48, 0.52)`. An empty name uses `#b8bec6` to `#8d949c` and no letters. A 1 px ring of white at 0.18 goes over it.
- The name: 16 px DemiBold, ink, centred, elided at the right, one line, with a shadow (`padding` 16, blur 0.5, offset y 1,
  black at 0.45). It is a heading for assistive technology.

### Status line (AC:149-181)

- 12 px, centred, wrapped, plain text, `topMargin` -2. Colour `danger` for an error, else `inkMuted`.
- Text: the authentication's status, else its hint. Every change of the text pulses the opacity 1, 0.4, 1 over two
  `motion` steps.
- Hints (LA:74-83): "Enter your password to unlock", "Fingerprint or enter your password", "Face or enter your password",
  "Face, fingerprint or enter your password".

### Response field (AC:190-291, SG)

- 200 by 32, centred, `topMargin` 4. Font 13 px, ink, left padding 12, right padding 32. Disabled (a check is running, or
  none is wanted) draws at 0.55.
- Masked with the system bullet unless the prompt asked for visible echo. Sensitive-data input hints when masked.
- The placeholder is a separate plain-text line: the prompt text while a prompt is open, else "Password", muted, elided,
  hidden once there is text.
- Surface: pill (radius 16), tint `glass`, 1 px outline `glassOutline`, `glassOutlineFocus` while focused (tweened over
  `motion`). On a renderer with programs the wallpaper behind is blurred under the tint (blur 1, max 48, multiplier 1.2,
  saturation 0.15); otherwise only the tint and the outline.
- Submit arrow: 24 px circle at 4 px from the right edge, white at 0.30 (0.45 pressed), a 12 px `go-next-symbolic` icon,
  shown only while there is text.
- Return submits. The text is handed over once and the field is cleared at that moment (AC:60-66).
- A rejected attempt shakes the field: x offset 0, -8, 8, -4, 0 in four steps of `motion / 2` (AC:228-255).

### Retry link (SL, AC:292-298)

"Try again": 28 px high, pill, text 12 px white, 10 px horizontal padding. Fill transparent, white at 0.18 on hover or
keyboard focus, 0.30 pressed; keyboard focus draws a 1 px ring of white at 0.5. Tab-focusable. Shown while the screen is
ready, no PAM conversation is active, no response is wanted and the unlock is not under way (SS:118).

### Bar (SB, SS:122-140)

The desktop `StatusBar` in the `locked` context: the bar surface and a 1 px divider; the search button dimmed and
disabled; the clock pill; the keyboard-layout pill (visible when the compositor exposes input sources); the controls
cluster; the notification bell with a count of 0. The system monitor pill (`SystemMetrics.qml`) shows only while the status
daemon's feed is fresh, before the layout selector: the monitors of `~/.config/bingux/monitors.ini` (processor and memory by
default), two to a column, each a caption, a value in rolling digits and the last 60 s as a 42 by 12 sparkline once there are 10 s
of history; the chart's end moves every 2 s. It takes the hover layer and the keyboard focus and does nothing on a press, as in
the QML. The feed is read by `bingux-statusd-client` (`crates/statusd-client`), the reader the top bar's plugins use too, so the
lock depends on no plugin host; the readouts are `bingux_ui::desktop::metric_readouts`, the component of the top bar's pill. See
`top-bar.md` for the pill metrics. The layout is the saved `top-right` order filtered by what the locked context allows (`DesktopLayout.js`).
Opacity follows `showingControls`: 420 ms in, 360 ms out, linear.

### OSD (SO, OsdCard)

The shared OSD card centred on each output, in the lock palette: fill `rgba(0,0,0,0.42)`, outline 1 px white at 0.16, ink and
accent white, muted ink white at 0.72, tile white at 0.12, track white at 0.22, no outer outline. The volume and
microphone keys act on the default devices on the lock (steps of 5%, stopping at 100%) and the card appears from the
service's request, 1.5 s per request. Details in `osd.md`.

## Motion

| What             | Property       | From to           | Duration        | Curve            | Trigger                 | Source             |
| ---------------- | -------------- | ----------------- | --------------- | ---------------- | ----------------------- | ------------------ |
| Clock enter      | y offset       | 24 to 0           | 420 ms          | OutCubic         | `entered`               | AS:292-300         |
| Clock fade       | opacity        | 0 to 1            | 420 ms          | linear           | `showingControls`       | AS:301-305         |
| Card enter       | y offset       | 28 to 0           | 420 ms          | OutCubic         | `entered`               | AS:335-343         |
| Card fade        | opacity        | 0 to 1            | 420 ms          | linear           | `showingControls`       | AS:344-348         |
| Bar fade         | opacity        | 0 to 1            | 420 ms          | linear           | `showingControls`       | SS:134-139         |
| Corner rows fade | opacity        | 0 to 1            | 420 ms          | linear           | `showingControls`       | AS:366-371         |
| Picture settle   | scale          | 1.03 to 1         | 840 ms          | OutCubic         | `entered`               | AS:264-270         |
| Exit clock       | y, opacity     | 0 to -16, 1 to 0  | 360 ms          | OutCubic, linear | `leaving`               | AS:292-305         |
| Exit card        | scale, opacity | 1 to 0.96, 1 to 0 | 360 ms          | InCubic, linear  | `leaving`               | AS:331-354         |
| Exit picture     | scale          | 1 to 1.04         | 360 ms          | OutCubic         | `leaving`               | AS:264-270         |
| Exit scrim       | opacity        | 1 to 0            | 360 ms          | linear           | `leaving`               | BV:229-234         |
| Status pulse     | opacity        | 1, 0.4, 1         | 120 ms + 120 ms | linear           | the status text changes | AC:164-180         |
| Reject shake     | field x        | 0, -8, 8, -4, 0   | 4 x 60 ms       | linear           | an error status begins  | AC:228-255, SS:160 |
| Field outline    | colour         | outline to focus  | 120 ms          | linear           | focus changes           | AC:217-222         |
| OSD card         | opacity, scale | 0 to 1, 0.9 to 1  | 160 ms          | OutCubic         | a request arrives       | `osd.md`           |

Everything is 0 under reduced motion. A new target during a move starts from the current value; the shake and the pulse
restart.

## States and input

A lock cycle, as `LockShell` and `LockAuthentication` run it (the compositor-side facts are in the route's section of the
plugin's page):

| State             | Shown                                                                              |
| ----------------- | ---------------------------------------------------------------------------------- |
| Starting          | the hint; the field disabled with the placeholder "Password"; no check started     |
| Prompting         | the prompt as the status line and the placeholder; the field enabled and focused   |
| Typing            | bullets (or text for a visible prompt) and the submit arrow                        |
| Submitted         | the field cleared and disabled; the status stays                                   |
| Failed            | "Authentication failed" in danger, shake, field disabled, "Try again"              |
| Too many attempts | "Too many authentication attempts" in danger, as Failed                            |
| Service error     | "Authentication service error" in danger, shake                                    |
| Unlocking         | "Unlocking…" in muted ink, controls fade out over 360 ms, then the session unlocks |

- Prompting and unlocking need a secure lock: no check starts before the compositor covers every output, and a success is
  honoured only on a secure lock.
- One authentication belongs to the session, not to an output (LA:6-10). All outputs show the same status; the typed text of
  an output stays on it until submitted.
- Keys: Return and KP Enter submit; Escape does nothing; Tab moves between the bar pill and the retry link; the volume and
  microphone keys act on audio. There is no way to dismiss the lock.
- Pointer: a click in the field focuses it; the arrow submits; "Try again" restarts the check.
- "Try again" resets the status, starts a new conversation and focuses the field.
- A password never goes to a log or an argument, and the field text is cleared at submit and on every new prompt.

## Data

| Value            | Source                                                                                    |
| ---------------- | ----------------------------------------------------------------------------------------- |
| Wallpaper        | the user's desktop wallpaper setting, an absolute path read once at start (LA:101-114)    |
| Name and picture | the accounts catalogue entry of the user (LA:85-99); the login name until it is read      |
| Clock            | the system clock, locale for 12 or 24 hour                                                |
| Keyboard layouts | the seat's input sources, asked of the top-bar plugin; a choice is sent through it too    |
| Biometrics       | whether fingerprint or face is available for the lock's authentication stack (LA:116-134) |

## Open and close

- Triggers: the lock shortcut (Super+L), the control centre's lock button, the compositor's lock request (`gnoblinctl
lock`, the screensaver interface, the session manager's lock) and the idle plugin's timers.
- The lock ends when the check succeeds. A second lock request while one is held does nothing. A crash of the lock program
  leaves the compositor locked and blank.

## Parity checklist

The scenarios in `tests/desktop/session/`, each also run against the Quickshell lock for the side-by-side captures: idle lock;
two characters typed; nine typed; wrong password; after Try again; correct password; the lock bar; two outputs.
States with no reference capture, shown from the QML's code: entrance and exit frames, the hint variants, an echoed prompt,
the tint without a wallpaper, the 12 hour clock, a long name, an account picture, the OSD on the lock.

## The port

The lock is `shell/lock` (`bingux-lock`), a bingux-ui client of `ext-session-lock-v1` (`design/shell.md`, "Decisions"). The
pieces are `bingux_ui::desktop::session` (views), `bingux_ui::session_lock` (the client path: one lock surface and root per output,
keyboard, pointer, unlock with a `wl_display.sync`), `crates/pam` (the conversation on a thread, the secret that wipes itself) and
`shell/lock/src/{model,app,layouts,osd,indicators,account,clock}.rs`.

- **Scale:** a surface is drawn at the compositor's preferred fractional scale when it offers `wp_fractional_scale_v1` and
  `wp_viewporter` (the buffer is attached at scale 1 and the viewport maps it to the logical size), and at the output's integer
  scale otherwise. Qt's Wayland platform does the same, so the QML lock drew at fractional scale too.
- **The field's glass:** on the glass palette the field draws the wallpaper behind it blurred (Gaussian, sigma 19 px: `blur 1`,
  `blurMax 48`, `blurMultiplier 1.2` of `MultiEffect`) and 15 % more saturated (`saturation 0.15`) under the tint, and the flat
  palette (software rendering) draws the tint alone, as `SessionGlass.qml` does.
- **The system monitor pill:** reads `bingux-statusd`'s metrics stream (`metrics-v1.sock`) (`shell/lock/src/statusd.rs`,
  `crates/statusd-client`). A record that breaks the contract in its readings drops the connection, and a feed silent for 5 s
  takes the pill away, as `Metrics.qml` does. The stream carries no keyboard layouts on Gnoblin 0.2.
- **The keyboard layout selector:** the selector is as wide as its widest label plus 32 px, and its label rolls to the new layout
  as `AnimatedCount` does. A pointer that rests on it brings the bubble with the layout's name and "Super + Space to switch" after
  500 ms (at once soon after another bubble). A press opens a 260 px menu under it inside the lock surface (lock surfaces cannot
  parent popups) with the row of the layout in use lit in the selection fill; the arrows move the light, which slides to the row it
  reaches in 120 ms along out cubic once the card has opened (`Behavior on y`, `DeskMenuSelection`), and the menu keeps the keys
  while it is up. Super+Space (with Shift, backwards) steps to the next layout with the menu up and its row lit, and letting go of
  Super closes it. The compositor keeps the chord for the lock surface while the session is locked, so the lock is the only
  program that hears it.
  **Where the layouts come from.** Only a plugin can read the seat's `input_sources` and `active_input_source` or call its
  `select_input_source` (the seat's tree is the session owner's, and `gnoblinctl` has no verb for it), and the top-bar plugin
  already holds them for its own selector. The lock therefore asks that plugin, with `gnoblinctl plugin call`, which the compositor
  serves to the session's owner while the session is locked (`shell/lock/src/layouts.rs`):
    - `top-bar::keyboard` lists the layouts and the one in use. The lock calls it when the program starts and when the keyboard
      first reaches a lock surface (a layout kept for each window may have changed with the focus), and after each choice.
    - A row calls `top-bar::keyboard-select TYPE ID`. The call is sent, not awaited, so the lock lists the layouts again every 40 ms
      for up to 2 s until the one it asked for is in use, which is also how it knows the choice worked. Nothing polls otherwise.
    - A choice that is refused, or that the seat does not show within 2 s, opens the menu again with "Could not change keyboard
      layout" under the rows. The reason goes to the program's log.
    - With no `top-bar` plugin running (it is switched off, or has not started) the call fails, the failure is logged, and the bar
      has no selector. A seat with no `input-sources` in the configuration lists none, so the selector reads `--` and chooses
      nothing. No daemon, socket or plugin of its own runs for the lock, and the lock stays a separate client of
      `ext-session-lock-v1`.
- **The Gnoblin lock screen:** `gnoblin/bingux.kdl` turns Gnoblin's bundled `lock-screen` plugin off with `lock-screen false`.
  A session's `config.kdl` reads it with `include "/usr/share/gnoblin/conf.d/*.kdl"` (Gnoblin's `include` takes absolute paths
  and globs, and a line written after it wins). `scripts/check-lock-binary.py` fails a package whose `bingux-lock` is a test
  build or not the lock program.

## Differences from the Quickshell lock

Each is accepted for the reason given; the box session tests (`tests/desktop/session/test_lock.py`) and the parity pairs say which
are visible.

| Difference                                                                                                        | Reason                                                                                                                                                                                                                    |
| ----------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Super+Space also works with the menu closed, and letting go of Super closes the menu it opened                    | Gnoblin isolates shortcuts while the session is locked (`docs/locking.md`), so the QML's global Super+Space never ran on the lock screen and only the open menu's own key handler did. The program reads the keys itself. |
| The wallpaper behind the field is blurred as a whole picture and cropped to the field; the QML blurs a crop of it | The renderer's image blur works on the picture it draws. The edge of the field differs by a few levels.                                                                                                                   |
| The selector shows a focus ring on the keyboard                                                                   | Added by `bar_control_surface` for every bar control; the QML shows focus as the hover layer alone.                                                                                                                       |
