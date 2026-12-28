# Secure session locking

Bingux supplies one lock-screen client. Gnoblin exposes secure
`ext-session-lock-v1` support; it does not choose a locker or own idle policy.
Hyprlock and other conforming clients remain valid alternatives. Bingux's is
`shell/lock`, a Rust program that draws with bingux-ui on a real session-lock
surface for every Wayland output (`bingux_ui::session_lock`), not a
layer-shell or regular window.

## Lifecycle

`/usr/bin/bingux-lock` is the independent lock client. It has no broker token,
D-Bus authority, or policy channel. It requests the Wayland lock and creates a
lock surface for each output, also for one that appears while the lock is held.
A password is accepted only after the compositor's `locked` event, which
confirms that every output is covered.

On authentication success the screen plays its exit (controls fade, the
wallpaper pushes in) and only then sends `unlock_and_destroy`, followed by a
`wl_display.sync` on a queue of its own. The callback is ordered after the unlock
request, so it proves the compositor processed that request before the client
exits. A failed sync is never replaced with a timer: the client remains alive
because it lacks completion proof. The compositor's `finished` event, which
ends a lock it did not grant or no longer holds, ends the client at once. A
lock-client crash while locked leaves the compositor locked and blanked.

The packaged `bingux-lock.service` has no `[Install]` section and is not a
dependency of `bingux.target`. `bingux-statusd` follows `gnoblinctl --json session watch` and, on the `session` object's
`lock_requested` signal (logind's `Lock`: `loginctl lock-session`) and its `before_sleep` signal (logind's `PrepareForSleep`),
answers with `systemctl --user start --no-block bingux-lock.service`. Starting a running unit does nothing, so repeated
requests do not stack lock clients, and the watch is followed again when the compositor restarts. The idle plugin answers the
same two signals by taking a lock of the compositor's own, which no locker can take over (it refuses `bingux-lock` with
`already-locked`), so `gnoblin/bingux.kdl` sets `lock-on-request false` and `lock-before-sleep false` on it. `gnoblinctl lock`,
`org.freedesktop.ScreenSaver.Lock` and the plugin's `lock-after` take that lock too and send no signal, so nothing starts the lock
client for them yet and a session locked that way shows the bare cover with no way to unlock it (`TODO.md`).

## Authentication

The client runs the PAM conversation itself (`crates/pam`, `shell/lock/src/model.rs`
for what the screen does in each state), configured as `bingux-lock`. The PAM library
is opened when a conversation starts, on a thread of its own, so a build needs no PAM
headers and a stack that waits (a fingerprint reader) never stalls the screen. The
typed answer is one buffer that is overwritten when it is sent, when the keyboard
leaves the lock, when a new prompt arrives and when the program ends; it is never in
the drawn tree, a log, an argument or the environment. It renders PAM's actual sequence of messages and
accepts both visible and hidden responses, so password changes, one-time codes
and other multi-prompt stacks work without assuming a single password prompt.
Responses are cleared immediately and never logged. When fprintd reports an
enrolled finger, a second, fingerprint-only conversation (`bingux-lock-fingerprint`)
runs beside the password one; either method unlocks.

A test build (`--features test-pam-dir`) reads its services from a directory named by
`BINGUX_LOCK_TEST_PAM_DIR`. The program that is installed is built without it, so the
environment cannot choose the stack that decides who may unlock.

The Fedora RPM installs `/etc/pam.d/bingux-lock` as a `%config(noreplace)`
file containing `auth include system-auth` and `account include system-auth` (the program runs `pam_acct_mgmt` after the
password, and a service with no account stack refuses every account). This follows the administrator's
Fedora authselect policy. Administrators must test their selected password,
fingerprint, smart-card and failure-lock configuration before enabling it.
Other distributions must provide an equivalent dedicated
`bingux-lock` PAM service; copying GDM's PAM file is not a portable contract.

## Appearance

The lock screen is drawn by `shell/lock` with the `bingux_ui::desktop` session components (`design/surfaces/session-lock.md` has
every size, colour and motion). It shows:

- the user's wallpaper, resolved by `bingux-session wallpaper` from the Bingux configuration (`desktop.wallpaper`, then the
  GNOME background setting). With no wallpaper the backdrop is a deep tint of the system accent colour, which follows the
  accent chosen in Settings even while the screen is locked (the colour scheme only changes how soft the accent is: the lock
  is always dark, with white ink);
- the date and clock at the top, in the locale's 12- or 24-hour format (the 12-hour clock shows AM or PM beside the time);
- the account picture (or a monogram), display name, a hint or status line, and a frosted password field at the bottom;
- the session bar at the top (next section).

Surfaces are translucent white, and the password field blurs the wallpaper behind it. On software rendering
(`BINGUX_SOFTWARE_RENDERING=1`) blur and shadows are off and the surfaces are plain translucent tints. Motion follows
`BINGUX_REDUCED_MOTION`. Each output is drawn at the compositor's preferred scale for it, fractional when the compositor offers
`wp_fractional_scale_v1`.

Gnoblin's bundled `lock-screen` plugin would draw over `bingux-lock` and take the keyboard. `gnoblin/bingux.kdl` (installed as
`share/gnoblin/conf.d/bingux.kdl`) turns it off with `lock-screen false`, and the session's `config.kdl` reads it with
`include "/usr/share/gnoblin/conf.d/*.kdl"` (an absolute path and a glob are both allowed; a line of the file's own after the
`include` wins). A session that does not include it turns the bundled lock screen off with `lock-screen false` in its own
`config.kdl`.

### Session bar

The bar at the top of the lock screen has the controls a locked session may use: the search button (dimmed), the clock, the
system monitor pill (the processor and memory readouts of the desktop's bar, with their 60 s graphs, while `bingux-statusd`'s
metrics feed is fresh), the keyboard layout selector, the cluster of network, volume and Bluetooth icons, and the notification bell. Only the selector does
something: its label rolls to the new layout, a resting pointer brings a tooltip with the layout's name and "Super + Space to
switch", and a press opens a menu (drawn inside the lock surface, because lock surfaces cannot parent popup windows) with the
layout in use lit. The menu lists the seat's layouts and switches to the one chosen: the lock asks the `top-bar` plugin for both
(`top-bar::keyboard` and `top-bar::keyboard-select`, through `gnoblinctl plugin call`), so the selector shows while that plugin
runs. Super+Space (with Shift, backwards) steps to the next layout with the menu up, and letting go of Super closes it
(`design/surfaces/session-lock.md`, "The keyboard layout selector"). The monitor pill and everything else are shown and answer
the pointer with its hover layer.
Nothing else opens from the lock: applications, search, tray menus, settings and notification content are not reachable.

### Volume keys and feedback

Gnoblin's session lock isolates shortcut paths, so the `wpctl` key bindings that
work on the desktop do not run while the screen is locked. The lock screen
handles these keys itself, as ordinary key presses on the lock surface:

| Key                    | Effect                                                   |
| ---------------------- | -------------------------------------------------------- |
| `XF86AudioRaiseVolume` | Raise the default output by 5 percent, up to 100 percent |
| `XF86AudioLowerVolume` | Lower the default output by 5 percent                    |
| `XF86AudioMute`        | Mute or unmute the default output                        |
| `XF86AudioMicMute`     | Mute or unmute the default input                         |

Raising or lowering the volume also unmutes the output. The lock screen stops at 100 percent. The desktop
key binding has no such limit.

A key press only changes the audio device. The card then comes from the record that `bingux-statusd` publishes on `osd-v2.sock`
for this screen (one for each output Gnoblin lists; see [desktop-shell.md](desktop-shell.md)), so a change made by any other
means shows the card too. The card is centred on each output, between
the clock and the password field, in the lock screen's own dark glass. A key that
changes nothing, such as volume up at 100 percent, shows no card.

Both need the `volume` capability, which the lock screen grants. There is no
brightness feedback: Gnoblin binds no brightness keys and nothing reads the
backlight. The greeter handles none of these keys.

### Transitions

The clock and the account slide in on the first frame. After a successful
unlock the controls fade, the identity shrinks slightly, the dim overlay lifts
and the wallpaper pushes in over 360 ms, then the
client sends `unlock_and_destroy`. The desktop that appears underneath shows
the same wallpaper, so the hand-over reads as the shell returning rather than
a cut. `tests/desktop/session/test_lock.py` drives the lock in a headless
Gnoblin session (`docs/desktop-testing.md`, "The lock screen test").

## Idle timeout

Bingux has no idle lock yet: set no `lock-after` on Gnoblin's `idle` plugin (see "Lifecycle" for why). The hypridle example
below is for other compositors.

### Optional hypridle integration

The example [hypridle-bingux.conf.example](hypridle-bingux.conf.example) uses
an `ext-idle-notify-v1` listener to start `bingux-lock` after idle time. It is
not installed, enabled, or merged into a user's hypridle configuration. Use it
only after confirming that the current compositor advertises both
`ext-idle-notify-v1` and `ext-session-lock-v1`; otherwise the timeout either
cannot fire or cannot lock securely.

The example is idle-only. Do not treat hypridle's `before_sleep_cmd` or
`inhibit_sleep=1` as proof a lock surface was presented: it only waits for the
command to spawn. `inhibit_sleep=3`, `on_lock_cmd`, and `on_unlock_cmd` depend
on Hyprland's private `hyprland-lock-notify-v1` protocol, so they cannot
provide a portable Gnoblin lock-before-suspend path. A future Bingux-owned
policy service must wait for a compositor-confirmed locked state before it
claims that guarantee.

The example starts `bingux-lock` directly. If
an idle listener starts a second client while one lock is active, the
`ext-session-lock-v1` compositor rejects that request with `finished`; the
second client exits without affecting the active lock.

## Protocol requirements

The compositor must advertise `ext_session_lock_manager_v1`. The protocol
requires one fresh, configured lock surface per output and makes normal client
content unavailable once it emits `locked`. The client must not be replaced
with a layer-shell surface: that only draws above ordinary windows and does
not secure input or hide the underlying session.

`bingux_ui::session_lock` draws a surface again when an output's size or scale changes and
makes one for an output that appears while the lock is held. The scale is the
compositor's preferred fractional scale (`wp_fractional_scale_v1` with `wp_viewporter`),
or the output's integer scale when it offers neither.
