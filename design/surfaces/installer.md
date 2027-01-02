# Surface: installer

The wizard the live image boots into. It collects the language, keyboard, network, time zone, computer name, disk and layout,
storage options and the first account, shows a summary, and drives `bingux-installer-daemon` to install. It is the native Gnoblin
plugin `shell/plugins/installer` (a library the compositor loads), and it replaces `distro/installer/shell/*.qml` of the Quickshell
shell. File and line numbers below are from that QML at the commit before its removal (the installer's own files, and with them
the `Kiosk*.qml` files of `shell/bingux` that only the greeter and the installer used); `IS` is `InstallerShell.qml`, `IW`
`InstallerWizard.qml`, `ST` `InstallerState.qml`, `SC` `InstallerSchema.js`, `IC` `InstallerClient.qml`, `ISc`
`InstallerScroll.qml`, `KS`, `KC`, `KP` and `KPS` the `Kiosk*.qml` files, and the pages are `Installer<Name>Page.qml`.

## Why it is a plugin, and what stays a program

The Quickshell installer was one `PanelWindow` per output on the overlay layer, with the keyboard on the first output only
(`IS:26-56`), inside its own Gnoblin session that also showed the top bar and the real Control Centre. That is the shape of a
plugin: a surface per output that takes the keyboard on the primary output. The socket and `nmcli` are on `Worker` threads
(`design/shell.md`, "Native plugins"), so nothing blocks the plugin thread.

A separate program needs a strong written reason, and the installer has none. What stays a program is the root daemon
(`distro/installer/bingux_installer`, a Python program on `/run/bingux-installer.sock`): it partitions disks as root and
checks the peer of each connection, which cannot happen in the compositor. The daemon is not part of this surface and the plugin
changes nothing in it. `design/shell.md` lists the daemon under "What stays a program" in place of the installer.

## Session

`bingux-live-session` starts `gnoblin --config /usr/share/bingux/installer/gnoblin.kdl`. The file replaces `installer.lua`.

The Lua session does not start on the pinned Gnoblin. The pin (`05f620cd`) has no Lua loader at all: its configuration is the
KDL document `config.kdl`, and `gnoblinctl config validate installer.lua` reports a syntax error. A compositor that cannot read its
configuration runs its built-in defaults, which is a black screen with no installer. The old `tests/installer-gnoblin-config.py`
could therefore only pass against a Gnoblin that is no longer pinned. `installer.kdl` holds:

| Block                            | What it does                                                                                                                                                                                                                                                                                                                                                                                |
| -------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `wallpaper`                      | Gnoblin's bundled wallpaper plugin (no `path`) with the packaged blurred picture, `default-blur.jpg`, under a `#161616` colour: what `compositor.background` set in the Lua file                                                                                                                                                                                                            |
| `top-bar`                        | the shell's bar with `context "kiosk"`: the clock, the keyboard layout and the controls pill live, the search button and the bell drawn dimmed and inert, the tray, the privacy marks and the recording indicator left out (`StatusBar.qml` showed the bar so in the installer); the controls pill asks for the Control Centre by `bingux.panel.request` once that plugin is in the session |
| `installer`                      | this plugin                                                                                                                                                                                                                                                                                                                                                                                 |
| the bundled plugins switched off | the ones that would answer the same keys or draw over the card: `overview`, `launcher`, `lock-screen`, `notification-toasts`, `window-switcher`, `window-frames`, `window-menu`, `alerts`                                                                                                                                                                                                   |

`bingux-statusd` is not started by the session file: the live account's user manager runs it (`bingux.target`), and a second copy
exits on the busy socket.

## Surfaces

Two buffer nodes per output, both in the `bottom` band, under the top bar (`top`) and every popup (`overlay`):

| Node                     | Size and place                                                                                              | Draws                                                                                            | Input                                                      |
| ------------------------ | ----------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------ | ---------------------------------------------------------- |
| `bingux-installer-scrim` | the whole output                                                                                            | nothing: a node `background` of black at 0.18 (`KS:88-93`)                                       | none                                                       |
| `bingux-installer`       | the wide card, `frameWidth` by `frameHeight`, centred, `round(bar / 2)` lower than the middle of the output | the kiosk card and its page; corners, outline and fill as node effects where the renderer allows | pointer; the keyboard on the primary output only (`IS:37`) |

The picture behind them is the session's wallpaper: the QML drew the blurred twin of the wallpaper itself (`KS:47-95`, the sharp
picture blurred in place while the twin is missing), and the Gnoblin session lets the wallpaper plugin draw it from the twin.
Only the primary output carries a card. The other outputs show the wallpaper and the scrim (`IS:53`, `KS:163`).

### Geometry at 1920 by 1080 (`KC:33-40, 127-217`)

| Quantity      | Rule                                                                                                                                                                                    | Value                       |
| ------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------- |
| `frameWidth`  | `round(min(0.9 W, (H - bar - 2 round(0.04 H)) 16 / 9))`, the bar being 32                                                                                                               | 1710                        |
| `frameHeight` | `round(frameWidth 9 / 16)`                                                                                                                                                              | 962                         |
| `uiScale`     | `max(1, min(1.5, frameHeight / 600))`                                                                                                                                                   | 1.5                         |
| `framePad`    | `round(frameHeight 0.06)`                                                                                                                                                               | 58                          |
| Card          | centred, `round(bar / 2)` below the middle; radius 20, 1 px outline of white at 0.12                                                                                                    | x 105 to 1815, y 75 to 1037 |
| Left column   | `0.34` of the inner width; back button 40 by 40 (times `uiScale`) at its top; title at 20% of the inner height; 34 px semibold title (26 px with a full body), 17 px muted lead at 1.25 |                             |
| Body          | right of the left column plus `framePad`, or the whole width when the page is `fullBody` (Timezone, Disk, Partitions, Storage, Account, Summary, Progress, Error, Finished)             |                             |
| Footer        | `round(44 uiScale)` high; secondary button bottom left, flat; primary bottom right, `round(150 uiScale)` wide                                                                           | 66 high, 225 wide           |

The `bingux_ui::desktop` components `KioskMetrics`, `kiosk_card`, `kiosk_page_stack` and `kiosk_screen` hold this, with nothing of
the installer in them; the legacy greeter's `GreeterScreen` will reuse them. The compact card (`KC:60-125`, for the greeter) is in
the component too.

**Line heights of the header.** The title's `lineHeight: 1.05` and the lead's `1.25` (`KC:168`, `KC:178`) are proportional, so Qt
takes each line as the face's natural line times the multiplier: the natural line is `ceil(ascent + descent)` of Adwaita Sans at
that size (62 px at 51, 48 at 39, 32 at 26), not the size itself. The glyphs sit at the top of that pitch, the baseline one ascent
under the line's top (`qquicktext.cpp`, `setLineGeometry`), so the title's first baseline is 49.4 px under the top of the
header and the lead's 25.2 px under its own top, which is the title's 65.1 px and the gap of 21 lower. A header of one title line
and one lead line is 126.1 px high (111.4 with the full body's 26 px title). `crates/ui/src/line_height.rs` has the rule, and
`px_qml_paragraph` draws a paragraph that much higher than the paragraph engine's own baseline (`skia_lift`: 2.7 px for the title,
6.8 for the lead). Before this, `kiosk.rs` took 1.05 and 1.25 times the type size as the line pitch: 11 and 7 px less than Qt's,
so the lead sat 11 px high and every full body page started 17 px high (the time zone map 187 px under the card's top; it is 204
now). The first reference captures (2026-12-20) drew Noto Sans, whose lines are 1.36 times the size, and showed these as
differences of 10, 20 and 27 px; the second set is in Adwaita Sans.

## Tokens

All of them are `bingux_ui` desktop tokens: the card is `DeskPaint::Popup` (opaque in the flat palette), nested cards
`Elevated`, ink `Text` and `Muted`, notices `Accent`, `Success`, `Warning` and `Danger`, the selected row's marker the accent, and
the card radius `Radius::Overlay` (20). The type scales with the card: every size below is `round(px uiScale)`.

## Page order (the code's, not the docs')

Welcome, Keyboard, Network, Timezone, Hostname, Disk, Partitions (manual mode only), Storage, Account, Summary, then Progress and
Finished or Error. `docs/installer.md` had Hostname after Account; it is corrected in the same change. Back returns to the page
that opened the current one (`KPS:17-35`); Welcome, Progress and Finished have no back (`allowBack: false`), the Error page does,
and it goes back to the Summary because Progress is replaced, not pushed (`IW:60-66`).

## Motion (`KP:14-33`, `ISc:68-72`, `Progress:48-60`)

| What                   | Property                                                                                          | Duration and curve          |
| ---------------------- | ------------------------------------------------------------------------------------------------- | --------------------------- |
| Page change            | the leaving page's opacity to 0 and `x` to 16 px (to -16 going back); the entering page's reverse | 120 ms linear and out cubic |
| Row fill, scroll fade  | colour, opacity                                                                                   | 120 ms linear               |
| Switch thumb           | `x` and width                                                                                     | 100 ms and 80 ms, out cubic |
| Indeterminate progress | the bar's position, back and forth, looping                                                       | 1400 ms in-out quad         |

The flat look is reduced motion: every duration is 0 and the sweep does not run (`Theme.reducedMotion` includes software
rendering, `Theme.qml:233`).

## Daemon and processes

One request per connection (`IC:19-75`): `probe` at start and at each activation of the Disk page, `install` with the plan, and
`cancel` on a connection of its own. The plugin runs each on a `Worker`, reads lines on that thread, and hands events to the plugin
thread through a queue and the shell's waker. A lost connection before the terminal line is the error `unavailable`
("The installer service stopped before it finished."), and for a probe "The installer service is not reachable.".

`nmcli` (the Network page), `bingux-live-switch live` (Try Bingux, Keep trying Bingux) and `systemctl reboot` (Restart) run as
child processes on workers. Their program names come from the block's `nmcli`, `live-switch` and `reboot` settings, so a
session test can name stand-ins.

## Where the plugin differs from the QML

These are the differences that are meant. The parity index names them, and each has its reason:

- The scroll bar thumb is at the right edge. The QML sets `x: root.width - width` (`ISc:33`), yet a capture of the Disk and
  Partitions pages shows the thumb 494 px from the left of the card, in the middle of the page and over the text of the Partitions
  page. Logging the bar's `x` and the Flickable's width in the running QML installer gives the cause: `x` is evaluated while the
  page is being built (the Flickable is 442 px wide then, so `x` is 434) and never again, though the width goes on to 994 and
  1594; the thumb stays 434 px into the body. The comment of `InstallerScroll` says the bar sits at the right edge, so that is
  the port, and `kiosk_scroll` draws it there on every page that overflows (the Disk page too: its list and its mode column
  share the one bar).
- A phase the step list does not know shows the daemon's own sentence in place of the raw word. `shrink` (an install alongside)
  is such a phase (`install.py:372`); the QML showed `shrink` and marked no step. It does not get a step of its own: the wording
  "Shrinking an existing partition" failed the copy check in two rounds (the check says the row is true only of an install
  alongside, and the facts the brief can cite do not say the list shows it only then). The wording is the owner's to decide.
- An ellipsis is the one character U+2026 (`Starting…`, `Looking for disks…`, `Working…`, `Joining NAME…`), as the written copy
  rules ask; the QML typed three dots.
- Strings are the plugin's literals. A shell plugin has no message catalogue yet, so the strings are in the code, as every other
  plugin's are.

## Behaviour kept from the QML on purpose

- The picture chosen on the Account page is never sent: the plan has no avatar field (`ST:243-262`). The page says "shown on this
  screen only".
- The daemon error codes that have no title in `errorTitle` (`SC:118-137`, `Error:40-49`) get the title "Installation failed":
  `no_free_space`, `not_gpt`, `cannot_shrink`, `bad_request`, `not_permitted`, `no_install` and `cancel_refused_after_commit`. The
  plugin invents no titles for them: they are for the owner to name. Their action is not the QML's for three of them:
  `no_free_space`, `not_gpt` and `cannot_shrink` are refused before the first write, so the button is "Choose another disk" (a
  retry of the same plan fails the same way). A `cannot_shrink` that arrives after the commit point (the shrink itself failed) is
  what the QML did with every code it did not list: "Try again", with the notice that the disk may be partly written.

## Where the plugin differs from the QML for safety

- Whether the disk was touched comes from the phase the failure arrived in (`validate` and `preflight` write nothing, `install.py`
  plans the layout inside `preflight`), not from the code: `payload_failed` in `preflight` says "Nothing on the disk was
  changed". A lost connection or an internal error says neither.
- Consent is for one plan, not one disk: the switch on the Summary holds only while the plan equals the one it was given for, and a
  failure spends it. "Try again" goes back to the Summary. The other-system switch is reset when another disk is chosen.
- Storage and Summary re-check a manual layout (encryption turned on after the layout).
- A probe that does not parse fails the Disk page with the reason, not an empty machine.
- The step list has a "Shrinking PARTITION" step for an install alongside (the daemon's sentence is "shrinking PARTITION"; the
  wording is the owner's to confirm), and an unknown phase leaves earlier steps done.
- The Wi-Fi password goes to `nmcli --ask` on its standard input. The result of the log save and of `bingux-live-switch` and
  `systemctl reboot` is shown. A refused Cancel is shown on the progress page.
- Cancel goes away when the daemon's `commit` phase arrives (`install.py` says it just before `begin_commit()`, which takes the same
  lock as a cancel request), not at `partition`. A Cancel already on the wire when the commit begins is refused
  (`cancel_refused_after_commit`) and shown; one that lands before `begin_commit()` ends the install `cancelled` with the disk untouched.
- `Europe/Amsterdam` is on the map: `zone1970.tab` folds it into Brussels, so `make-assets.py` adds it from `zone.tab`.
- A probe without `capabilities` offers only `erase` (`ST:37-43`), where the README says it means all four modes. The real daemon
  always sends them.
- Language names are the QML's ASCII spellings (`Francais`, `Espanol`, `Portugues`).

## Tests

- `crates/ui/src/desktop/kiosk_tests.rs`: the kiosk components at 1x and 2x, both schemes and the flat palette, with the geometry of
  the table above read back from the frame.
- `shell/plugins/installer/tests/contract.rs`: the plugin on Gnoblin's test compositor against a fake daemon on a socket. The
  daemon answers by the computer name of the plan, so the tests script it through the wizard's own state: the card's place and
  keyboard, every page's title on a walk through the manual path, Back keeping the choices, a probe on every opening of the
  Disk page and after a failed probe, the plan the daemon hears for an erase with every option on, free space, an install
  alongside and a manual layout, a result, Cancel before and after the commit (including a Cancel the daemon refuses), each
  error code the daemon can send with its page, button and sentence about the disk, a service that stops after the partition
  phase, a retry that needs a new yes, the saved log, and the programs (`nmcli` with the password on its standard input,
  `bingux-live-switch`, `reboot`, and one that is not there).
- `tests/desktop/session/test_installer.py`: the whole wizard with the virtual keyboard and pointer on the software and the gles
  renderers: to the Finished page, the Error page and Cancel, and one walk that makes a choice on every page with the pointer
  and the keys and stops on the Summary with the consent on and no install asked of the daemon.
- `distro/installer/tests/unit`: the daemon's own tests, unchanged.
