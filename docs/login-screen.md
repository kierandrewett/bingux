# Login screen

The login screen belongs to [Bingux OS](../distro/README.md), the image built from
`distro/`. The `bingux` package for Fedora, Debian and Arch does not include it: those
systems keep their own display manager (GDM, SDDM or another), and the package creates
no greeter account.

Bingux OS ships its own login screen, the `greetd-greeter` plugin. It is a greetd greeter:
greetd owns the PAM conversation and the privileged session start, Gnoblin
(`gnoblin --config`) is the compositor it runs on, and the greeter
is a native plugin of that compositor (`design/surfaces/greetd-greeter.md`).

```mermaid
sequenceDiagram
    participant greetd
    participant Gnoblin as gnoblin --config
    participant Greeter as greetd-greeter plugin
    participant Session as user session
    greetd->>Gnoblin: bingux-greeter-session (as the greeter account)
    Gnoblin->>Greeter: load, with GREETD_SOCK
    Greeter->>greetd: create_session, responses
    greetd-->>Greeter: auth messages, success
    Greeter->>Greeter: play the exit
    Greeter->>greetd: start_session (wayland-sessions Exec)
    Greeter->>Gnoblin: log out
    greetd->>Session: gnoblin (user session)
```

## Install

The image's `bingux` package places these files (`make install OS_IMAGE=1`; paths for
the default prefix):

| File                                                   | Purpose                                                                                                                  |
| ------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------ |
| `bin/bingux-greeter-session`                           | greetd command: exports the session type, gives the greeter account a writable `HOME` and runs Gnoblin                   |
| `share/bingux/greeter/gnoblin.kdl`                     | Gnoblin greeter session file: autostarts statusd, loads the bar, the Control Centre and the greeter plugin               |
| `lib/bingux/plugins/libbingux_shell_greetd_greeter.so` | the greeter plugin                                                                                                       |
| `share/bingux/greeter/greetd.toml`                     | greetd configuration example                                                                                             |
| `share/polkit-1/rules.d/50-bingux-greeter.rules`       | lets the greeter account restart and shut down                                                                           |
| `lib/tmpfiles.d/bingux-greeter.conf`                   | creates `/var/lib/bingux/greeter` for wallpaper snapshots and `/var/lib/bingux/greeter-home`, the greeter account's home |

Point greetd at the session command in `/etc/greetd/config.toml`:

```toml
[terminal]
vt = 1

[default_session]
command = "bingux-greeter-session"
user = "greeter"
```

`user` is the account the greetd package created (`greeter` on Arch, `greetd`
on Fedora). Then enable `greetd.service` and disable any other display
manager. The greeter session runs `bingux-statusd` for keyboard layouts and
the `greetd-greeter` plugin; nothing else starts before someone signs in.

## Screenshots

![The Bingux login screen](images/bingux-os-login.webp)

A wrong password keeps the field open with greetd's message:

![The login screen after a wrong password](images/bingux-os-login-wrong-password.webp)

The control centre opens from the top bar's status pill, the same panel the
desktop uses:

![The control centre on the login screen](images/bingux-os-control-centre.webp)

The shots come from `tests/desktop/session/test_greetd_greeter.py`, which saves them in the session test's artefact folder.

## What the screen shows

The card is the compact kiosk card, centred horizontally and a little below the middle of the primary output. Every output shows
the backdrop: the selected account's wallpaper (its blurred copy when there is one) under a tint and a scrim.

- The remembered account: picture or monogram, display name, a hint line and the password field. The hint says when a fingerprint
  reader or face recognition is enrolled for that account.
- "Switch user" opens the account list, with "Other..." for a name that is not listed.
- The session link under the field opens the list of `wayland-sessions` entries and ticks the current one; Gnoblin is preferred on
  first use. With one entry there is nothing to choose.
- The top bar (the `top-bar` plugin in its `greeter` context): clock, keyboard layout, and a status pill that opens the Control
  Centre (the `control-centre` plugin in its `greeter` context) with the network, battery, Restart and Shut Down. Nothing on
  the greeter launches an application or reaches a user's settings; see
  [Secure session locking](locking.md#session-bar) for the rules.

Accounts come from `bingux-session users`: passwd entries in the login UID
range, with the GECOS full name and the AccountsService icon. Sessions come
from `bingux-session sessions`, which reads `wayland-sessions/*.desktop` from
the XDG data directories.

### Wallpapers

The greeter account cannot read home directories, so each user's wallpaper is
published for it. `bingux-greeter-export.service` (part of `bingux.target`)
runs `bingux-session export` when the user's Bingux configuration changes; it
copies the resolved wallpaper to `/var/lib/bingux/greeter/<user>/`, a directory
only that user can write. The greeter only trusts a snapshot whose directory is
owned by the account it names. Accounts without a snapshot, and the "Other"
prompt, keep the last shown wallpaper or a deep tint of the accent colour.

The installer runs `bingux-session export` as each new account inside the target
(`configure.seed_greeter_snapshots`), so the first login screen already shows that
account's wallpaper and blurred twin, the same wallpaper the first session paints.
Without it, the first greeter shows the accent gradient until the first login.

### Wallpaper blur

Alongside the snapshot wallpaper, `bingux-session export` writes a blurred,
dimmed copy named `wallpaper-blur` (`/var/lib/bingux/greeter/<user>/wallpaper-blur`).
It is the path to use for the blurred backdrop. The blur is a Gaussian with a
sigma of 32 px and the brightness is 0.65; both values are the constants
`WALLPAPER_BLUR_RADIUS` and `WALLPAPER_DIM` in `services/session/src/snapshot.rs`.
If blurring fails, the plain wallpaper is kept and any stale `wallpaper-blur`
is removed. The packaged default wallpaper gets the same treatment at build
time: `bingux-session blur-wallpaper` writes `default-blur.jpg` beside
`default.jpg`, and firstboot installs it for the live account as `wallpaper-blur`.

A new account's first session has no snapshot yet. The skel `config.kdl` carries no background:
Gnoblin's `config.kdl` has no setting for the compositor's background picture (a Gnoblin gap), so
the compositor's first frame is Gnoblin's own colour until the `wallpaper` plugin draws the
account's picture (`desktop.wallpaper`, else the GNOME background setting the package's gsettings
override points at the packaged default).

### Remembered choice

After a successful login, `bingux-session remember USER SESSION` stores the
choice in `$XDG_STATE_HOME/bingux/greeter.json` of the greeter account; the
next start preselects it.

## Failure handling

- A wrong password keeps the field open, shakes it and shows greetd's
  message. The next response opens a new greetd conversation, so the user
  only types the password again.
- If greetd is not reachable (`GREETD_SOCK` unset or the socket gone) the
  status line says so and the field stays disabled.
- A session entry without an `Exec` line is reported as "No session is
  available to start".
- Power actions go through `systemctl`; a refusal (missing polkit rule) is
  shown in the status menu.

## Hand-over to the session

Once greetd accepts the credentials the screen holds still for
360 ms (no wait under reduced motion or on the software renderer); the controls are disabled and the status reads "Starting ...", and nothing moves. Only then does the
greeter send `start_session`, after `bingux-session remember` has returned. When greetd
accepts it, the greeter asks its own compositor to log out, which ends the greeter session, and greetd starts Gnoblin for the user.

The greeter's compositor shows no black between the greeter and its client. The user's compositor does show Gnoblin's own colour between the login and the wallpaper plugin's first picture (a Gnoblin gap, below):

- The greeter's compositor paints the remembered account's wallpaper as its
  background. `bingux-greeter-session` asks
  `bingux-session greeter-background` for that block, writes a file in the
  greeter account's runtime directory that includes the packaged session file
  and then names the picture, and passes it to `gnoblin --config`.
- The user's compositor cannot paint the greeter's blurred copy first: `config.kdl` has no compositor background setting.
  `bingux-session export` still writes `~/.config/gnoblin/conf.d/bingux-background.lua`, which Gnoblin does not read. The file goes
  when Gnoblin has the setting and the export writes it into `config.kdl`.
- The desktop wallpaper fades in sharp once the `wallpaper` plugin is ready.

What remains is the modeset between the two compositors, which is the
kernel's and the display's, not the shell's.

The greeter exports `BINGUX_CONTINUING=1` to the session it launches. When the
desktop shell sees it (`SessionContext.continuing`), the wallpaper and top bar
are already where the greeter left them: the wallpaper's first show skips the
zoom and the bar skips its slide-in, so nothing enters again. The sharp wallpaper
fades in over the blurred copy the compositor paints. Lock and kiosk shells
ignore the flag. A desktop started without the variable (a cold start from
another login path) keeps the zoom and slide-in.

## Start-up cost

Gnoblin runs `systemctl --user start gnoblin-session.target` before it starts the
process that sends the compositor its configuration, and the compositor gives up
after 10 s without it. `bingux.target` sets `DefaultDependencies=no`, so that start
does not wait for the helper units it wants (the wallpaper export takes about 4 s of
CPU), and the wallpaper export runs in idle time. With the default the wait was 6.5 s
on four busy CPUs and 14 to 22 s in the E2E boots; without it, 0.4 s.

The greeter account has its own user manager, so the packaged `bingux.target`
would start the user desktop helpers for it. The search, status, portal and
wallpaper-export units carry `ConditionUser=!greeter` and `ConditionUser=!greetd`
so they start only for real users. The greeter's Gnoblin autostart already runs
the status service. The greeter's shell does not start the gsettings readers in
`Theme.qml`: they run only in the desktop shell. `bingux-os` ships
`greetd.service.d/plymouth.conf`, which orders greetd after
`plymouth-quit-wait.service`, so the greeter takes the display once the splash
releases it. The GRUB menu waits 5 seconds (`distro/profile/grub`).

## Testing

- The plugin's unit tests, `shell/plugins/greetd-greeter/tests/contract.rs` (a stand-in greetd on a real socket) and `tests/pages.rs`
  (each page of the card on both renderers) run with `cargo test -p bingux-shell-greetd-greeter`.
- `tests/desktop/session/test_greetd_greeter.py` runs the greeter session (`gnoblin --config` with the session file) against a
  stand-in greetd, drives it through the virtual pointer and keyboard on the software and GL renderers, rejects one password,
  accepts the next and checks the `start_session` command and environment. It saves a screenshot of each state.

`tests/session-context.test.py` keeps the widget contexts and the capability
gate explicit.
