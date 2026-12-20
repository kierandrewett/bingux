# bsm packaging, boot and recovery

How bsm is installed, started, switched on and off, tested in a VM, and
recovered when it does not come up. The design is in
[architecture.md](architecture.md). Status of every item is in
[Status](#status).

bsm belongs to Bingux OS. It is built only by the image's `bsm` PKGBUILD
(`distro/packages/bsm`); the `bingux` package for Fedora, Debian and Arch does not
contain it. bsm is opt-in. Installing the `bsm` package changes nothing about how a
machine logs in. Two things switch it on:

- the **live image** starts bsm when the kernel command line has `bingux.bsm`
  (a boot menu entry passes it);
- on an **installed system** an administrator runs
  `bsm-set-display-manager enable`.

Both leave greetd installed, so going back is one command or one reboot.

## What the package installs

| File in the repository                   | Installed as                          | Purpose                                                                                                                                                                       |
| ---------------------------------------- | ------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `bsm/core` (`bsm`, `bsmctl`)             | `/usr/bin/bsm`, `/usr/bin/bsmctl`     | The compositor and session manager, and its CLI.                                                                                                                              |
| `bsm/helper`                             | `/usr/libexec/bsm/bsm-helper`         | Root helper for PAM and uid changes.                                                                                                                                          |
| `bsm/host`                               | `/usr/libexec/bsm/bsm-host`           | Bridge between bsm and one hosted Gnoblin.                                                                                                                                    |
| `bsm/appearance` (`bsm-imgconv`)         | `/usr/libexec/bsm/bsm-imgconv`        | Sandboxed avatar and wallpaper converter.                                                                                                                                     |
| `data/bsm/bin/bsm-fallback`              | `/usr/libexec/bsm/fallback`           | Starts greetd when bsm failed for good.                                                                                                                                       |
| `data/bsm/bin/bsm-set-display-manager`   | `/usr/bin/bsm-set-display-manager`    | Switch the display-manager role (never run by the package).                                                                                                                   |
| `data/bsm/systemd/*`                     | `/usr/lib/systemd/system/`            | `bsm.service`, `bsm-seatd.service`, `bsm-helper.socket`, `bsm-helper.service`, `bsm-fallback.service`.                                                                        |
| `data/bsm/sysusers/bsm.conf`             | `/usr/lib/sysusers.d/bsm.conf`        | Accounts `bsm` and `bingux-greeter`; `bsm` is a member of `bingux-greeter` because it chowns the greeter sockets to that group (EPERM otherwise, found in the first VM boot). |
| `data/bsm/tmpfiles/bsm.conf`             | `/usr/lib/tmpfiles.d/bsm.conf`        | `/run/bsm`, `/run/bsm/sessions`, `/var/lib/bsm`, the greeter's home.                                                                                                          |
| `data/bsm/share/tmpfiles-active.conf`    | `/usr/share/bsm/tmpfiles-active.conf` | Applied by `bsm.service` only, see [Privacy](#privacy).                                                                                                                       |
| `data/bsm/dbus/org.bingux.Session1.conf` | `/usr/share/dbus-1/system.d/`         | Bus policy: `bsm` owns `org.bingux.Session1`; every local account may call it, bsm decides per call.                                                                          |
| `data/bsm/polkit/50-bsm.rules`           | `/usr/share/polkit-1/rules.d/`        | See [Polkit and logind](#polkit-and-logind).                                                                                                                                  |
| `data/bsm/pam/bsm-login`, `bsm-unlock`   | `/etc/pam.d/`                         | PAM services of the helper.                                                                                                                                                   |

The files are in the `bsm` package of the Bingux OS image, built from
`distro/packages/bsm/PKGBUILD` (`make bsm` and `make install-bsm` build and install
them; `scripts/install-bsm.sh` does the work). No package written by pkgsmith contains
them: the `bingux` package for Fedora, Debian and Arch is for systems that keep their
own display manager (`docs/packaging.md`). The package installs no PAM file for the
greeter (the greeter does no authentication) and no `Alias=display-manager.service`.

The greeter itself, `bingux-bsm-greeter`, and its QML belong to the `bingux` package of
the image, which is built with `make install OS_IMAGE=1`. `bsm` depends on `bingux` and
`gnoblin`; nothing in `bingux` or `gnoblin` depends on `bsm`.

## Boot order

```text
plymouth-start -> ... -> plymouth-quit-wait ---+
systemd-logind, dbus ----------------------+   |
bsm-seatd.service (root, seat devices) ----+---+--> bsm.service (User=bsm)
bsm-helper.socket -------------------------+          |  Type=notify, WatchdogSec=30
                                                      +--> bsm-helper.service (root, socket-activated)
                                                      +--> greeter + hosted sessions (started by the helper)
```

- `bsm.service` is `WantedBy=graphical.target` and `Before=graphical.target`:
  bsm takes the display-manager role and does not replace `graphical.target`.
  It `Conflicts=` and orders after `getty@tty1.service`, like greetd and GDM.
- bsm is ordered after `plymouth-start.service` only. It starts while the splash still has the
  display, `ExecStartPre=` runs `plymouth deactivate`, and `ExecStartPost=` runs
  `plymouth quit --retain-splash` once `READY=1` (greeter on screen) was sent;
  `plymouth-quit.service` is ordered after bsm by a drop-in. Measurements, limits and rollback:
  [boot.md](boot.md).
- `bsm-seatd.service` is bsm's own seatd, socket group `bsm`. seatd 0.9.3 has no
  option for the socket path (it listens on `/run/seatd.sock`; setting
  `SEATD_SOCK` for the server was tried and ignored), so the unit
  `Conflicts=seatd.service`. bsm reaches it through `LIBSEAT_BACKEND=seatd`.
- `bsm.service` reports `READY=1` after the compositor is ready, the D-Bus name
  is acquired and the control socket is bound, and sends `WATCHDOG=1` at half of
  `WatchdogSec`. A unit that stops reporting is restarted
  (`Restart=on-failure`, at most three starts per minute).
- `OnFailure=bsm-fallback.service` runs `/usr/libexec/bsm/fallback` when the
  start limit is hit. It writes a runtime drop-in that empties greetd's
  `ConditionKernelCommandLine` for this boot and starts greetd, so the machine
  never stays without a login. The enabled units are not touched, so the next
  boot tries bsm again.

### Hardening and what is deliberately not set

`bsm.service` runs as `bsm` with an empty capability set, `NoNewPrivileges`,
`ProtectSystem=strict` (writable: `/run/bsm`, `/var/lib/bsm`,
`/var/lib/bingux/greeter`), `ProtectHome=yes`, a private `/tmp`, address
families `AF_UNIX` and `AF_NETLINK` only, and no realtime or SUID. Not set:

- `PrivateDevices`: bsm opens the GPU render node.
- `MemoryDenyWriteExecute`: Mesa drivers generate code at run time.
- `SystemCallFilter` and `RestrictNamespaces`: not profiled against the GPU
  stack yet.

`bsm-helper.service` has **no sandboxing and no limits at all**: no
`ProtectSystem`, `ProtectHome`, `PrivateTmp`, `PrivateDevices`, `NoNewPrivileges`,
mount namespace, seccomp filter, capability bounding set or rlimit, and not even
the harmless-looking `LimitCORE=0`, `SystemCallArchitectures=native` or
`RestrictRealtime=yes`. The greeter and every hosted desktop are started by that
process and inherit all of them: a read-only `/usr`, no setuid binaries
(`unix_chkpwd`, polkit's agent helper), no core dumps, no 32-bit programs, no
realtime threads for audio. The helper protects its own secrets with
`PR_SET_DUMPABLE=0`. `KillMode=process` keeps hosted sessions alive when the
helper restarts; `pam_systemd` moves each session's supervisor into the user's
logind scope, outside the helper's cgroup, and the next helper adopts it.

## Switching bsm on and off

### Installed system

```sh
sudo bsm-set-display-manager status
sudo bsm-set-display-manager enable          # next boot: bsm is the login manager
sudo bsm-set-display-manager enable --force  # replace a display manager that is not greetd
sudo bsm-set-display-manager disable         # back to the one that was replaced
```

`enable` records the display manager it replaces in
`/var/lib/bsm/previous-display-manager`, disables it, enables `bsm.service` and
`bsm-helper.socket`, and points
`/etc/systemd/system/display-manager.service` at `bsm.service`. It refuses to
replace an alias that points at something else unless `--force` is given, so a
GDM alias is never clobbered by accident. It never starts or stops a running
login manager, so it is safe to run from a graphical session; the change takes
effect at the next boot. `disable` removes the alias and enables the recorded
display manager again.

Removing the `bsm` package removes the alias and enables greetd again
(`pre_remove` in `bsm.install`).

The same by hand:

```sh
sudo systemctl disable --now bsm.service bsm-helper.socket   # careful: --now ends the graphical session
sudo rm -f /etc/systemd/system/display-manager.service
sudo systemctl enable greetd.service
```

### Live image: the `bingux.bsm` kernel parameter

The image carries drop-ins under `/etc/systemd/system` (source:
`data/bsm/image/`, laid over the image by `distro/container-build.sh`):

| Unit                                                                          | Condition                                |
| ----------------------------------------------------------------------------- | ---------------------------------------- |
| `bsm.service`, `bsm-seatd.service`, `bsm-helper.socket`, `bsm-helper.service` | `ConditionKernelCommandLine=bingux.bsm`  |
| `greetd.service`                                                              | `ConditionKernelCommandLine=!bingux.bsm` |

`bsm.service` and `bsm-helper.socket` are enabled in the image, so with
`bingux.bsm` bsm runs and greetd does not; without it nothing changes from the
greetd image. The boot menus have the entry _Bingux OS live with bsm session
manager, experimental_ (GRUB, syslinux and systemd-boot). The live account is
`live` with password `live`, as always.

To try bsm from the default entry, edit the boot entry and append `bingux.bsm`
(systemd-boot: press `e`; GRUB: press `e`; syslinux: press `Tab`).

## Recovery

- **Blank or frozen screen.** `Ctrl+Alt+F3` for a text console (measured in QEMU: `chvt 3` and
  `Ctrl+Alt+F3` work, the greeter returns intact with input; see [boot.md](boot.md)). A root
  shell is also on the serial console (`ttyS0`) in the live image.
- **bsm does not start.** After three failed starts in a minute (the start limit),
  `bsm-fallback.service` starts greetd, so a login screen appears anyway. It waits for that
  outcome; it does not start greetd at the first failed attempt.
  `systemctl status bsm` shows why.
- **Boot straight to a text login.** Add `systemd.unit=multi-user.target` to the
  kernel command line, then `bsm-set-display-manager disable`.
- **Boot without bsm once.** Remove `bingux.bsm` from the command line (image) or
  add `systemd.mask=bsm.service` (installed system).
- **Restore greetd for good.** `sudo bsm-set-display-manager disable`.

### Logs

```sh
journalctl -b -u bsm -u bsm-helper -u bsm-seatd -u bsm-fallback
journalctl -b -u bsm -p warning
bsmctl status          # read-only; any local user
bsmctl sessions
bsmctl outputs
bsmctl transitions
bsmctl monitor --json  # live event stream, one JSON object per line
```

Logs carry session ids and generations, never credentials. The helper logs PAM
service names and result codes only.

## Privacy

bsm shows the last user's avatar and wallpaper before anyone signs in. For that
it keeps a **greeter-safe copy** of each account's avatar and wallpaper (resized
and re-encoded by `bsm-imgconv`) in `/var/lib/bingux/greeter/<uid>/`.

- The copies are readable by the `bingux-greeter` account and by `bsm`, on a disk
  that may be unencrypted even when `/home` is encrypted. Anyone with the disk
  can see them.
- An account opts out with `show_personal_images = false` (greeter profile); bsm
  then publishes no image paths for it and the greeter shows the neutral
  fallback. Existing copies are removed on the next publication.
- Appearance records are whitelisted values (scheme, accent, clock format,
  reduced motion); no path of a user's home directory is ever given to the
  greeter. bsm does not open paths under a home directory at all: the user's own
  publisher passes image file descriptors.
- The greeter Quickshell runs as `bingux-greeter` with a private home and
  runtime directory, loads only the system QML, and connects to bsm's brokered
  sockets.
- `/var/lib/bingux/greeter` is shared with the greetd login screen, where it is
  sticky and world-writable (`bingux-greeter.conf`) so each account can publish
  its own snapshot. While bsm runs, `bsm.service` takes it over (`ExecStartPre=`
  applies `tmpfiles-active.conf`: owner `bsm`, mode 0755), so a hostile local
  account cannot create a `<uid>` directory there first. The next boot without
  bsm restores the shared mode.

## Polkit and logind

A hosted session is a logind session without a seat (decision D4). Polkit treats
such a session as not local, so desktop actions that default to "allow on the
active local session" ask for an administrator password instead.
`/usr/share/polkit-1/rules.d/50-bsm.rules` handles two subjects, and returns
"not handled" for everything else, so no default is weakened for anyone else:

1. **The `bsm` account** may call `org.freedesktop.login1` power off, reboot and
   suspend (and their `-multiple-sessions` variants). bsm checks the caller
   itself first: a hosted caller through polkit `CheckAuthorization` for the
   single or the `-multiple-sessions` action depending on the other running
   sessions, the greeter through `[greeter_power]` in `/etc/bsm/bsm.toml`
   (default: suspend, reboot and power off allowed), then the inhibitors; only
   then does bsm call logind, behind its cover. `-ignore-inhibit` is never
   granted.
2. **Hosted sessions.** A subject whose logind session reports `Service=bsm-login`
   (the PAM service of hosted logins; only root can create a logind session, so
   an unprivileged process cannot claim it), `Class=user`, `Remote=no`, and
   `Active=yes` gets `YES` for a fixed list of actions whose own `allow_active`
   default is `yes`: login1 power off, reboot and suspend (the single-session actions only: the `-multiple-sessions` variants keep their stock administrator authentication, so a standard user cannot take the machine down while another account is signed in; bsm asks polkit for them when another account has a running session and treats "needs authentication" as a refusal); udisks2 mounting,
   unlocking, ejecting and powering off the user's own removable media;
   NetworkManager network control, scanning, enable/disable and own and system
   connection settings; power-profiles-daemon switching; colord (except
   `install-system-wide`). The greeter account gets nothing.

Everything else keeps its default and therefore stays denied or asks for an
administrator: `*-other-seat`, `*-other-user`, `*-system`, `halt`, firmware,
package and hostname changes. A direct `systemctl reboot` by a hosted user is
allowed like on any local desktop but bypasses bsm's cover; the cover only exists
for requests that go through bsm.

Verified in the QEMU image (2026.10.27, user `live` signed in through bsm; `pkcheck
--process` on that session's Gnoblin):

| Action                                                   | Result          |
| -------------------------------------------------------- | --------------- |
| `login1.reboot`, `reboot-multiple-sessions`, `power-off` | yes             |
| `udisks2.filesystem-mount`                               | yes             |
| `NetworkManager.network-control`                         | yes             |
| `color-manager.create-device`                            | yes             |
| `udisks2.filesystem-mount-system`                        | auth_admin      |
| `login1.halt`                                            | auth_admin_keep |

`loginctl show-session` of the hosted login: `Type=wayland`, `Class=user`,
`Service=bsm-login`, `Remote=no`, `Active=yes`, `State=active`, `Seat=` (empty),
`VTNr=0`, `Desktop=gnoblin`, `LockedHint=no` while unlocked and `yes` while bsm
shows the lock scene (checked in the walkthrough). `systemctl --user` for the
user is `running`; `loginctl show-user` shows a second session of class `manager`
(the user manager). PipeWire and WirePlumber run as user services and the
bridge is a PipeWire client. Not verified: audio output and camera access
(the VM has no sound or camera device), the `bsm` account's own logind calls
for suspend, and `pkcheck` for a session of another service name.

## Testing

| Command                                                                                             | Runs                                                                                                                                                                              |
| --------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `python3 tests/bsm-frames.test.py`                                                                  | Unit tests of the frame measurements on synthetic fades and slides.                                                                                                               |
| `python3 tests/bsm-headless-e2e.py`                                                                 | `bsm --backend headless` with the test helper; skips (exit 77) until bsm offers it.                                                                                               |
| `python3 tests/bsm-qemu.py [--iso ISO] [--smoke]`                                                   | The acceptance walkthrough in QEMU with two displays.                                                                                                                             |
| `flock /tmp/bsm-vm.lock python3 tests/bsm-qemu-security.py`                                         | Security scenarios in QEMU (S3 suspend, SeaBIOS boot through the syslinux menu, logind and polkit findings); results in `security-scenarios-results.md` and `logind-findings.md`. |
| `python3 tests/bsm-vm-inject.py stage` then `python3 tests/bsm-qemu.py --inject /tmp/bsm-vm/inject` | The same against an older image, with freshly built binaries injected over 9p.                                                                                                    |

`tests/bsm-qemu.py` needs QEMU with OVMF, `ffmpeg`, a host render node
(`BINGUX_DISTRO_DISPLAY=sw` uses software graphics) and about 8 GB of free memory
for the guest. It writes to `distro/out/bsm-test/`: `checks.json` (name to
bool; a blocked step counts as false), `steps.json` (passed, failed, blocked or
skipped, with the reason), `report.txt`, `serial.log`, PNG stills per display, CSV
series of fade opacity and slide offset per display, the progress milestones with
times, `bsmctl` dumps, the monitor log, and the journal of the bsm units. The
video and the working files stay under `/tmp/bsm-vm` (`BSM_VM_DIR`).

One VM at a time: `tests/bsm-qemu.py` and `tests/bsm-vm-debug.py` take an exclusive
`flock` on `/tmp/bsm-vm.lock` (`BSM_VM_LOCK`) for the VM's whole life, so they queue behind
any other bsm VM test, and `tests/bsm-qemu.py` writes `load.json` with the load average
before and after. Several guests at once, or a busy host, starve the guest's Gnoblin
and fail at `BinguxLaunched`; treat a result taken with a load average above 8 as
suspect. Cargo builds in `tests/bsm-vm-inject.py` use `-j4`.

Exit status: 0 every step passed, 1 a check failed, 2 nothing failed but a step
is blocked.

### Two displays

One `virtio-vga-gl` device with `max_outputs=2` gives the guest one DRM card with
two connectors (`Virtual-1`, `Virtual-2`). QEMU reports the second as
`disconnected` until the display side hands it a size; the harness asks that
head's VNC server for a 1280x800 desktop (`SetDesktopSize`), after which both
connectors are `connected` and both heads deliver frames. Each head has its own
VNC server and recorder. Checked against the 2026.10.24 image: boot passes with
both connectors connected and 1280x800 frames on both heads.

### What the frame checks measure

Frames are sampled about 40 times a second per display (the video itself runs at
10 fps). On the decimated luma plane:

- **Fade over the greeter** (new login): per frame, the opacity of the desktop on
  top of the greeter, taken as the median of `(frame - greeter) / (desktop -
greeter)` over the pixels where the two differ. The test asserts it stays under
  0.06 until bsm reports `animating`, then rises monotonically from under 0.1 to
  over 0.9 with at least three intermediate frames, each intermediate frame fits
  `(1 - a) * greeter + a * desktop` within a small error (the greeter stays visible
  under the rising desktop, no black flash), and both displays cross 50 % within
  150 ms of each other.
- **Slide up** (unlock, switch back): per frame, the translation `y` for which the
  top `H - y` rows equal the locked scene's rows `y..H` and the bottom `y` rows
  equal the desktop. The test asserts `y` rises monotonically from 0 to the full
  height, the revealed strip is the existing desktop, and early speed exceeds late
  speed (ease-out).
- **Greeter killed while locked**: no frame in the next 12 s is more than 12 %
  desktop, and every frame is the lock scene or an opaque cover.

These measurements are unit-tested on synthetic transitions
(`tests/bsm-frames.test.py`). The scenario itself has **not** been run against a
booted bsm: no image contains bsm yet.

### Hot injection

`tests/bsm-vm-inject.py stage` builds the crates into `/tmp/bsm-target/packaging`
and runs the PKGBUILD's own `package()` into `/tmp/bsm-vm/inject/root`, so the
staged tree is the package. `tests/bsm-qemu.py --inject DIR` shares it with the
guest (`-virtfs`, tag `bsminject`), copies it over the live root, creates the
accounts, reloads D-Bus and polkit, stops greetd and starts bsm. Limits:

- Host builds link the Fedora host's libraries. The injected binaries need the
  same sonames in the Arch guest; `apply.sh` runs `ldd` and prints every missing
  library (`--build container` compiles in an Arch container instead).
- `bsm-host` links libpipewire through bindgen: the host needs the system libclang. The inject script sets `LIBCLANG_PATH` to `/usr/lib64` because a developer shell may export one for another toolchain (an ESP clang fails with `__float128 is not supported`); `BSM_LIBCLANG_PATH` overrides it.
- Gnoblin is not injected. Hosted mode is part of the Gnoblin build, so steps that
  need a hosted Gnoblin report `blocked` until the image is rebuilt.
- `--shell` packs the QML tree into a new `bingux-shell.sxa`; that is enough for
  QML-only changes of the greeter. C++ plugin changes need the image.

## Troubleshooting

| Symptom                                        | Check                                                                                                                                                                                          |
| ---------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Greetd login appears instead of bsm            | `cat /proc/cmdline` has no `bingux.bsm`; or `bsm-fallback` ran: `journalctl -u bsm-fallback`.                                                                                                  |
| `bsm.service` fails at once                    | `journalctl -u bsm -b`. Missing `bsm-seatd`: `systemctl status bsm-seatd`. No GPU: the DRM backend needs `/dev/dri/card*` and a free VT.                                                       |
| `bsm-helper.socket` inactive                   | `systemctl status bsm-helper.socket`; the socket is `/run/bsm-helper/helper.sock`, owner `bsm`, mode 0600.                                                                                     |
| Login says the password is wrong               | `journalctl -b -u bsm-helper`; try `su - USER`. Lockout comes from `pam_faillock`: `faillock --user USER`.                                                                                     |
| Desktop never appears after the progress bar   | `bsmctl monitor --json` shows the stage that stopped; the greeter offers Retry after a failure. `journalctl -b --user-unit gnoblin* _UID=UID`.                                                 |
| Two greeters, or a black screen on one monitor | `bsmctl outputs`; `ls /sys/class/drm/*/status`. Hotplug is handled by bsm; a stuck output needs `systemctl restart bsm`, which ends hosted sessions' foreground state (they come back locked). |
| `bsmctl` says access denied                    | Read-only commands work for any local user; `lock` and `logout` only for the caller's own session; `select-user` for root.                                                                     |

## Status

Values as in architecture.md.

| Item                                       | Status                                     | Evidence                                                                                                                                                                                                                                                                                                                                     |
| ------------------------------------------ | ------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Units verify                               | implemented and tested                     | `systemd-analyze verify --root` on a staged tree: `bsm`, `bsm-seatd`, `bsm-helper` (service and socket), `bsm-fallback` load without error (the seatd man page is missing on the Fedora host only).                                                                                                                                          |
| D-Bus policy                               | implemented and tested                     | `xmllint --noout`; a `dbus-daemon` started with the file in its include directory parses it (its only complaint is that user `bsm` does not exist on the Fedora host). Per-caller behaviour on a real system bus: unverified.                                                                                                                |
| Polkit rules                               | implemented and tested                     | Evaluated by polkitd in the VM: `pkcheck` results in the table under Polkit and logind.                                                                                                                                                                                                                                                      |
| sysusers, tmpfiles                         | implemented and tested (parsing)           | `systemd-sysusers --root` on a scratch root creates both accounts and the `render` membership; `systemd-tmpfiles --root --create` creates every directory (the chown needs root, so ownership and modes are unverified). In the injected VM run the accounts were created on Arch.                                                           |
| PKGBUILD, `bsm.install`                    | implemented and tested (build)             | `makepkg` ran in the Arch container three times (`distro/build.sh --step package:bsm`); the package installs into the image and runs. `bsm.install` hooks, and `Package contains reference to $srcdir` (panic paths in the binaries), are not addressed.                                                                                     |
| Boot entries and image drop-ins            | implemented and tested (drop-ins)          | The walkthrough boots the image with `bingux.bsm` (SMBIOS command line extra): bsm starts, greetd is skipped (`unmet condition check ConditionKernelCommandLine=!bingux.bsm`). The menu entries themselves are not booted: the harness bypasses the menu. Booting without the parameter is covered by the earlier smoke run only for greetd. |
| Two-display QEMU harness                   | implemented and tested                     | Two connected connectors and two frame streams (`boot` step).                                                                                                                                                                                                                                                                                |
| Acceptance walkthrough                     | implemented and tested                     | `python3 tests/bsm-qemu.py` on the rebuilt 2026.10.27 image, no injection: 10 of 10 steps, 135 checks pass, two displays, two real accounts, real PAM, real hosted Gnoblin and Bingux (`distro/out/bsm-test/`, about 6 minutes). Transitions run at 3 to 4 s in this test, see below.                                                        |
| Frame measurements                         | implemented and tested                     | `tests/bsm-frames.test.py`, 10 tests.                                                                                                                                                                                                                                                                                                        |
| Hot injection                              | implemented and tested (mechanics)         | Against the 2026.10.24 image: 9p mount, tree copied, accounts created, units loaded, `ldd` clean for the helper. bsm itself could not run: `bsm/core` is not built yet and the image has no seatd.                                                                                                                                           |
| `OnFailure=` fallback                      | implemented and tested                     | Injected units with a bsm that exits 127: three starts, start limit hit, `bsm-fallback.service` ran and greetd with its greeter was running again.                                                                                                                                                                                           |
| Plymouth handover without a blank frame    | implemented and tested (QEMU, staged boot) | 0 frames between splash and greeter, no CRTC disabled, no modeset after the splash, no fbcon restore (`distro/out/bsm-test/boot/`, boot.md). Hard colour cut, real hardware untested. Needs an image rebuild to ship.                                                                                                                        |
| VT switching away from bsm (`Ctrl+Alt+F3`) | implemented and tested (QEMU)              | `chvt` and Ctrl+Alt+F3 round trips, greeter intact, input back (boot.md).                                                                                                                                                                                                                                                                    |

### Image build and walkthrough

```sh
distro/build.sh --gnoblin ~/dev/gnoblin-bsm-wt --step package:gnoblin   # Gnoblin on feat/bsm-hosted, committed
BINGUX_ARCHIVE_FROM_HEAD=1 distro/build.sh --step package:bingux        # archives Bingux HEAD
BINGUX_ARCHIVE_FROM_HEAD=1 distro/build.sh --step package:bsm
distro/build.sh --step iso
python3 tests/bsm-qemu.py                                               # newest ISO, writes distro/out/bsm-test/
```

The Gnoblin worktree needs its submodules (`git submodule update --init`, and
`git fetch --tags` inside `subprojects/xdg-desktop-portal-gnome`) or the source
bundle step fails. The bsm package builds in about 10 minutes, the image in 13
minutes after the packages.

### What the walkthrough proves, and what it does not

Slowed transitions. The VNC capture of the guest delivers a new picture about every
0.3 s, so a default 420 ms fade would give one sample. `tests/bsm-qemu.py` writes
`/etc/bsm/bsm.toml` with 3 to 4 s transitions (`--default-timings` keeps the defaults)
and measures those. The default durations and the exact curves are asserted by the
compositor's own trajectory tests (`bsm/compositor`), not by the VM.

Measured at 4 s: opacity of the new desktop over the greeter rises monotonically from
0 to at least 0.8, the greeter stays visible under it (blend residual under 6 luma
levels), no frame is black, both displays cross 50 % within 1 s; the unlock slide moves
from 0 to the full height, monotonically, shows the existing desktop underneath, and
covers most of the distance in its first quarter (ease-out); the logout fade ends on
the greeter; killing the greeter shows no frame of the desktop's top bar and no black
frame; the power fade darkens to the cover colour; a denied reboot (blocking
inhibitor) ends as `failed: inhibited` and restores the scene; a real power off ends
with QEMU's `SHUTDOWN` event.

Not proven: behaviour with default timings in the VM, real GPU drivers (the guest
has virgl only), real monitors, suspend, DPMS, hotplug, multi-session-per-user, and
frame stalls and CPU or GPU cost (spec phase 9).

## Review follow-ups (packaging side)

From `docs/archive/review-manager.md` F4 and F5 and `docs/archive/review-helper.md` F4, F8, F9 and F11:

| Finding    | Change                                                                                                                                                                                                                                                                                                                                                                                                                   | State                                                                                                                             |
| ---------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------- |
| manager F4 | `*-multiple-sessions` removed from the hosted whitelist in `50-bsm.rules`; `/etc/bsm/bsm.toml` ships with explicit `[greeter_power]` (the manager ignores greeter reboot and power off while a session runs).                                                                                                                                                                                                            | Rule logic run in Node; not yet run in the VM (see below).                                                                        |
| manager F5 | Unconfirmed whether polkitd answers `CheckAuthorization` from the `bsm` account for another uid's subject. The walkthrough has two probes (`probe_power` in `tests/bsm-qemu.py`): `bsmctl reboot` from inside the hosted session's scope with a blocking inhibitor, with one session (expects `inhibited`: polkit allowed it) and with two (expects a refusal that is not `inhibited`), and it saves the polkit journal. | Not run to a result: see "Host load". `org.freedesktop.policykit.read` is not added until a run shows the refusal.                |
| helper F4  | `/run/bsm-helper` 0711 and `/run/bsm-helper/sessions` 0700 root in tmpfiles; `bsm-helper.socket` `DirectoryMode=0711`.                                                                                                                                                                                                                                                                                                   | Shipped; helper-side checks are BsmHelper's.                                                                                      |
| helper F8  | PAM `substack`.                                                                                                                                                                                                                                                                                                                                                                                                          | BsmHelper (they own `data/bsm/pam`).                                                                                              |
| helper F9  | `hostedSession` caches the `loginctl` answer per logind session id (256 entries).                                                                                                                                                                                                                                                                                                                                        | Logic tested in Node (one spawn for repeated checks).                                                                             |
| helper F11 | `bsm.service`: `ProtectKernelTunables`, `RestrictNamespaces=user net`, `DevicePolicy=closed` with `DeviceAllow=char-drm rw` and `char-nvidia* rw`. `bsm-seatd.service`: `CapabilityBoundingSet` (SYS_ADMIN, SYS_TTY_CONFIG, CHOWN, FOWNER, DAC_OVERRIDE, DAC_READ_SEARCH), `RestrictNamespaces=yes`, `PrivateTmp`, `ProtectKernelTunables`, `ProtectKernelLogs`, `ProtectClock`, `RestrictRealtime`.                     | Not verified in the VM: see below. If DRM or seat access breaks, bisect with drop-ins under `/run/systemd/system/bsm.service.d/`. |

### Findings from the security VM runs

- `bingux-greeter-export.service` fails with `Permission denied` under bsm (the greeter
  cache root is owned by `bsm`) and restarts every 3 s in each hosted session; the shell
  has to skip it when `BSM_SESSION_ID` is set (ShellIntegration).
- `pkaction` shows `implicit active: yes` for the `*-multiple-sessions` login1 actions, so
  removing them from the rule only withholds a grant if polkit does not count a seatless
  hosted session as active and local. Whether the `-multiple-sessions` gate bites for a
  hosted caller is not proven; `probe_power` with two sessions is the test.
- `bsmctl reboot --json` without `--wait` returns before bsm's polkit check and the check
  then fails with `NameHasNoOwner` (the caller's bus name is gone): the manager should
  authorise by the caller's pid or hold the check for a live name (BsmManager).

### Host load

On the day of these changes the development host ran at a load average of 55 to 70
(other builds and VMs). With that load the guest's Gnoblin Lua worker is restarted
during start-up (`gnoblin: restarting Lua runtime worker`, configuration falls back to
the built-in defaults, so Bingux's autostart never runs and bsm times out at
`BinguxLaunched` after 120 s). The same failure happens with the unmodified, previously
passing 2026.10.27 image and no injection (`--only boot,greeter,login-a`), so it is the
host, not these changes. The boot and greeter steps still pass. The hardening and the
polkit probes therefore have **not** been confirmed by a green walkthrough; rerun
`python3 tests/bsm-qemu.py --inject DIR` on a quiet host before rebuilding the image.
