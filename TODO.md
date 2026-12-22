# Bingux TODO

This file tracks work that still affects the standalone desktop shell. Finished
work belongs in Git history and does not stay here as a second changelog.

## Release blockers

- [ ] Build the packages in the Packages workflow on GitHub runners (`packages.yml`
      has not run yet). `make prefix` and `make packages` write them on any machine
      with the distribution's build dependencies.
- [ ] Install the RPMs with `dnf` into a clean user account, start the user target
      and open Settings and Files from a Gnoblin session.
- [ ] Decide how COPR gets the Rust crates and the prebuilt Skia archive
      (`design/userspace.md`, question 8).
- [ ] Merge the app packages into the Bingux OS image and sign the pacman
      repository (`design/userspace.md`, section 5 and question 9).
- [ ] Verify Gnoblin login, logout, lock and unlock with the packaged shell.
- [ ] Verify a compositor without Gnoblin still starts the general shell.
- [ ] Package or document a matching Qt 6 QMLTermWidget build for the terminal.
- [ ] Publish the first COPR build only after the clean install check passes.

## Login screen and lock screen

- [x] Bingux greeter for greetd on Gnoblin's greeter mode (`docs/login-screen.md`).
- [x] Shared `SessionScreen` for the lock screen and the greeter, with the
      session bar, session contexts and the capability gate.
- [x] Compositor background on both sides of the login so no frame is black.
- [x] Answer Gnoblin's `gnoblinctl session lock` request by starting
      `bingux-lock` from `bingux-statusd`.
- [x] Lock, unlock with the password and log out in the QEMU test
      (`tests/distro-boot.py`), with Gnoblin `a05f29ae`, `2317ff42` and
      `4f33ee52` (frame callbacks, lock surface paint, commits after the lock
      surface is gone). Not tried on real hardware.
- [x] `bingux-statusd` answers logind's lock request (`lock_requested`) and the sleep that logind announces (`before_sleep`) by
      following `gnoblinctl --json session watch` (the event name it waited for before did not exist).
- [ ] **Needs the owner.** `gnoblinctl lock`, `org.freedesktop.ScreenSaver.Lock` and the `idle` plugin's `lock-after` take a lock of
      the compositor's own (`run_lock_calls`, locker `internal`) and send the session no signal. `bingux-lock` cannot take that
      lock over: the compositor refuses its request with `already-locked` (the session log of
      `test_a_logind_lock_request_starts_the_lock_program_through_statusd` before `idle { lock-on-request false }` shows
      `the request was refused ... reason="already-locked"`). With `lock-screen false` that cover has no prompt. Until this is
      decided, an idle timeout (`lock-after`) leaves a blank cover that nothing can unlock, so no `lock-after` may be set.
      Options: (a) a Gnoblin setting that starts a configured locker for internal lock requests; (b) a Bingux idle timer in
      `bingux-statusd` (`ext-idle-notify-v1` and the Power page's `lock-delay`) with the plugin's `lock-after` unused.
      The idle scenario in `tests/desktop/session/test_lock.py` fails until one exists.
      Before sleep, statusd starts the program but does not hold the sleep until the lock is up (`delay_sleep` is a plugin call).
- [ ] Adopt `StatusBar` in the desktop top bar, greeter, lock and kiosk; the component exists and `tests/status-bar-parity.py` matches the desktop top bar.
- [ ] Let the locked `StatusBar` show the user's own extensions once an extension
      capability contract exists; today `contexts` is recorded only.
- [ ] Verify the greeter on real hardware: fingerprint hint, multi-monitor,
      the exit into a fresh session.

## Bingux OS

- [x] Build the live image (`distro/build.sh`) and run `tests/distro-boot.py`:
      greeter, sign-in, wallpaper, lock, unlock and log out in headless QEMU.
- [x] Install to a blank virtual disk with `bingux-os-install` (archinstall),
      boot it through its own bootloader and sign in: `tests/distro-install.py`.
- [x] Document how the pacman repository is published
      (`distro/publish-repo.sh`, `distro/README.md`).
- [x] Name the image Bingux OS everywhere the user sees it: boot menus, splash
      (Plymouth `bingux` theme), motd, `/etc/os-release` and `/etc/issue`; checked by
      `tests/distro-branding.py`.
- [ ] Rename the remaining Arch strings the user can see: the choose-mirror
      tool and the archinstall package name stay, the pacman mirror list stays Arch's.
- [ ] Publish the repository for real and sign its packages and database; today
      it is unsigned (`SigLevel = Optional TrustAll`).
- [ ] Boot the image on real hardware and install there. The installer needs
      UEFI; a BIOS-only machine is not supported yet.
- [ ] Let `bingux-os-install` pick the disk from a list, and offer encryption.
- [ ] Ejecting the installation medium while the live session is still shutting down
      hangs the shutdown: the live root squashfs is read from that device. The installer
      test keeps the medium attached through Restart and ejects it only after the guest
      has reset. Future option, not now: evaluate `copytoram` or `rd.live.ram`.

## Boot and handover baseline

- [x] Five back-to-back `tests/distro-boot.py` runs on the 2026.10.21 ISO
      (`distro/out/baseline/`): runs 1, 3, 5 passed; run 2 failed 8 checks, run 4
      failed 13. Submit-to-session-bar: run 1 10 s, run 3 18 s, run 5 11 s; run 2
      318 s (second typing at 411 s); run 4 never started a session.
- [x] Run 2 cause, in the harness: it slept 10 s and typed the password while the
      screen still showed the bare wallpaper; the keys were lost and the greeter
      sat at an empty field until a second typing. `tests/distro-boot.py` now waits
      for the greeter clock, and retypes once if the greeter is still up after a
      minute. Not re-run.
- [x] Black installer kiosk (c0c2c3a ISO, 4 of 4 boots, `MUTTER_DEBUG=kms` log in
      one): `distro/installer/gnoblin/installer.lua:12` called `os.getenv`, and
      Gnoblin's Lua has no `os` library ("attempt to index a nil value (global
      'os')"). Gnoblin then runs its built-in defaults: black background, no
      `bingux-installer-ui`, nm-applet and the other XDG autostart programs. Fixed:
      `~/.config/gnoblin/conf.d` path, and the greeter's `bingux-statusd` autostart is
      off (the live account's user manager already runs one; the second exits on the
      busy socket and Gnoblin shows "bingux-statusd exited with status 1"). Checked
      in the booted ISO by replacing the file and restarting the compositor: the
      installer card paints, with no error panel. Test:
      `tests/installer-gnoblin-config.py` (Gnoblin's own loader).
- [ ] Gnoblin (owner): a fallback configuration leaves the screen black. With the
      broken config the compositor paints two frames and stops: last
      `BACKEND: Unclipped stage paint` at 02:15:34.468, page flip presented at
      02:15:34.541, then no stage paint for minutes; virtio-gpu fences 15/15, plane 35
      keeps FB 47 (allocated by gnoblin); pointer motion and a new client do not
      repaint. `chvt 2; chvt 1` repaints at once and shows the "Configuration failed
      to load" panel. Same on a compositor restart with the broken config. The
      recovery panel must queue a stage redraw when it appears.
- [x] Black live installer on 5f53de8.iso: UEFI runs 1, 3, 4, 5 and BIOS run 6 of the E2E
      agent, and 5 of 5 boots in my VMs on a loaded host (`~/.cache/bingux-black2/runs/boot1..5/bundle.txt`;
      in-guest replays `exp2` to `exp6`). Two failures, one cause: the guardian waits for the
      helper units before it starts the supervisor. - Gnoblin's guardian runs `systemctl --user start gnoblin-session.target`
      (`gnoblin-runtime-environment.c:441`, called at `gnoblin-runtime.c:265`) before it spawns the
      session supervisor (`gnoblin-runtime.c:323`) that sends the compositor its configuration. The
      compositor stops waiting 10 s after it started (`gnoblin-control-connection.c:235`). The start job
      waited for `bingux.target`, so for `bingux-greeter-export.service` (run 1: "Consumed 4.257s CPU
      time over 8.199s wall clock time", then "Reached target Bingux helper services" and "Reached target
      Gnoblin graphical session" in the same second). Login to that target: 14 s (run 1), 15 s (run 3),
      19 s (run 4), 16 s (run 5), 19 s (run 6); 7 s in the good run 2. - A. The compositor times out first. My boot 3: `session-last.log` "05:08:10 compositor spawned
      pid=828", "05:08:25 session supervisor spawned pid=1133", "compositor pid=828 exited
      status=1"; `compositor-last.log`: "Failed to receive Gnoblin runtime config: timed out waiting
      for Gnoblin runtime configuration". The guardian exits, greetd starts the greeter (runs 3, 5, 6;
      the greeter hit the same slow start in runs 3 and 5 and stayed black). Gaps spawn to supervisor
      in my five boots: 13, 22, 15, 20 and 18 s. - B. The compositor survives and the Lua runtime falls back (runs 1 and 4: supervisor and worker
      pids far apart, worker with `--resume-runtime-worker`, nm-applet registered). Journal of a
      replay with the new script (`exp5/new1.txt`): "gnoblin: runtime supervisor: compositor did not
      complete the private runtime handshake" (10 s after the supervisor), then "restarting Lua
      runtime worker", "configuration fell back to the built-in defaults: The Lua runtime restarted;
      built-in defaults are being applied"; or "could not suspend Mutter for supervisor recovery;
      keeping the session alive: Mutter did not acknowledge worker suspension" and the note
      `$XDG_RUNTIME_DIR/gnoblin/config-fallback` reads "Lua runtime recovery failed. The compositor is
      still running, but configuration and Lua callbacks are unavailable" (`exp4/new1.txt`).
      `installer.lua` never loads, `bingux-installer-ui` never starts. - Not Xwayland: no Xwayland error in any `compositor-last.log` ("Using public X11 display :0");
      the installer comes up in good boots. The hand-run abort ("Failed to open Xauthority file")
      had no logind session.
      Measured on four busy CPUs: `systemctl --user start gnoblin-session.target` took 6.54 s and
      0.41 s with `bingux.target` `DefaultDependencies=no` (`exp1`). The first start of the compositor
      still takes 14 to 30 s on this host ("Running Mutter" to "Using Wayland display name"), even with
      the libraries in memory (a warm-up unit made no difference to the first try, so it is not
      shipped); the second takes 2 to 3 s.
      Fixed here: `bingux.target` `DefaultDependencies=no`; `bingux-greeter-export.service` and the
      image's `pacman-init.service` (9 s of CPU) yield the CPU; `bingux-live-session` starts the
      compositor again (3 tries) when it exits with an error, has no `compositor-v1.sock` after 60 s, or
      writes a fallback note, and logs to the journal (`journalctl -t bingux-live-session`). In-guest
      replay (caches dropped, 6 busy loops): with the old files 0 of 3 reached the installer (2 of the 3
      ended in the greeter); with the final script 9 of 9 did, each after one restart: 59 to 62 s
      with the busy loops (`exp5/new1,2`), 43 to 51 s without them (`exp6/new1,2`), and 35 to 50 s in the
      five runs that also had the libraries read first (`exp5/warm*`, `exp6/warm*`). Tests: `tests/live-session.test.py`,
      `tests/session-start-load.test.py`. Not run: a real E2E boot of a rebuilt ISO.
- [ ] Gnoblin (owner): the three start-up limits are fixed times, and a loaded machine passes them
      (see the item above for the log lines). (1) Spawn the supervisor before `activate_session()`, or
      start the target with `--no-block`: the compositor's 10 s clock runs while the guardian waits.
      (2) The worker's 10 s handshake limit (`STARTUP_TIMEOUT_MS`, `gnoblin-runtime-worker.c:340`) and the
      supervisor's 3 s `WORKER_CONFIG_TIMEOUT_MS` should count from the compositor's readiness, or be
      much longer: the first start takes 14 to 30 s here. (3) After "could not suspend Mutter for
      supervisor recovery" the session stays up with no Lua runtime and no way to start the shell:
      exit with an error so the login manager can start the session again.
- [ ] Black greeter on the 2026.10.21 and 2e59048 ISOs (run 4, fin2, fin3): in every
      black boot `pgrep -c -f bingux-greeter` was 3 or 2 (the Gnoblin processes,
      whose `--config` path contains `bingux-greeter`); in every good boot it was 4
      (the same plus the greeter client). So the greeter client never started: the
      compositor ran a fallback configuration, then hit the redraw bug above. Likely
      trigger (not proven): Gnoblin kills the first Lua worker when it has not sent a
      configuration within 3 s (`WORKER_CONFIG_TIMEOUT_MS`) and retries with embedded
      defaults; boots are slow and loaded at that moment. Not reproduced: on c0c2c3a,
      four greeter restarts with dropped caches and four busy CPUs all painted the
      login card, and no log showed a fallback. Those runs kept no Gnoblin log; next
      black boot, read `~/.local/state/gnoblin/session-last.log` and look for "did not
      produce a startup configuration in time". Update: on 5f53de8.iso the same slow start
      reproduced for the live session (previous item), through the compositor's 10 s limit and
      the worker's 10 s handshake limit; the 3 s worker limit did not fire in any log I kept.
      `bingux-greeter-session` has no restart loop yet, so a greeter that starts slowly can
      still stay black.
- [ ] Gnoblin (owner): first frame waits for `activate_session()`. The guardian spawns
      the session supervisor (which produces the compositor's configuration) only
      after the dozen `systemctl --user` and D-Bus commands; the compositor blocks on
      that configuration. Guardian to "Running Mutter": 7.3, 6.6, 6.0 and 5.5 s in four
      boots. Then 4.9 to 6.8 s more to "Added device" (cold squashfs reads).
- [x] Capture: frames come from the VNC framebuffer only (QMP screendump removed,
      `tests/distro_capture.py`, commit 862e055).
- [x] Session, greeter and lock detection (`tests/distro_capture.py`): greeter by
      its login card; session by the bar clock text, a lit top strip and blue
      wallpaper. The bar-text test rejects the Plymouth splash, which matched the
      old session test. Lock by the lock clock box.
- [ ] Verify the GL renderer (`virtio-vga-gl`) in QEMU. Not verified: no run records
      which display path was taken, and the serial log and reports contain no
      renderer string. Add a probe that reads the compositor's GL renderer.
- [x] Boot menu timeout: the UEFI ISO boots through systemd-boot (`loader.conf`,
      15 s from releng) and BIOS through syslinux (`TIMEOUT 150`); GRUB only reads
      `loopback.cfg`, so the earlier GRUB change did not reach a normal boot. Menu on
      screen 15.6 s in four boots. Now `efiboot/loader/loader.conf` and
      `syslinux/archiso_sys.cfg` wait 5 s, and syslinux's DEFAULT names `bingux`
      (releng's `arch` label does not exist). Expected: 10 s less per boot.
- [x] `ldconfig.service` on every live boot: the overlay root has no
      `/etc/.updated`, so `ConditionNeedsUpdate` held and the linker cache was rebuilt
      before `sysinit.target`: 20.7, 20.9, 17.1 and 20.4 s on the path to greetd.
      Every live entry now passes `systemd.condition_needs_update=0` (the image
      already has the cache, hwdb, catalogue and accounts from pacman's hooks).
      Expected: about 20 s less. `tests/distro-startup.py [--iso ISO]` checks both.
- [ ] Start-up costs left (c0c2c3a, host seconds since power-on, four boots): OVMF
      6-7 s; loader reads kernel and the 245 MB initramfs (105 MB of it Nvidia GSP
      firmware from the `kms` hook) in 4-12 s; kernel and initramfs 3.6-6.3 s;
      `bingux-os-firstboot` 1.5-2.1 s before greetd; Plymouth quits at 56.6-73.6 s and
      the console shows until the first compositor frame at 69.6-89.3 s (Gnoblin, see
      above); first installer card 3.8 s after the wallpaper on a cold QML cache,
      1.2-1.5 s warm (compositor restarts). `pacman-init.service` (9.6-11.7 s of key
      generation) runs during the compositor start.
- [ ] The installer's first frame is the bright, unblurred gradient for about 0.1 s
      (frame mean 53.7, then 37.9) before the dimmed background; seen on every
      installer start.
      installer.lua now names the packaged blurred wallpaper before the drop-ins load
      (not yet seen in a boot; `tests/installer-gnoblin-config.py` did not build its probe
      against the current Gnoblin build tree). Verify on the next ISO.
      ISO rebuilt with 6a9ecd7: `tests/distro-boot.py` passes (boot menu 6.3 s, installer
      interactive 52.4 s, live desktop bar 56.2 s after Try). The first-frame brightness
      itself was re-measured on the uefi install run (install-test-uefi/live/flow.mp4, 10 fps luma):
      console 16 at 43.7 s, then the dimmed installer background at 65.6 s (mean 38); no
      bright 53.7 frame between them. Full-rate frame events not checked for a single-frame flash.
- [ ] Greeter user manager (fix 4): `bingux.target` pulled bingux-searchd,
      bingux-statusd, xdg-desktop-portal-bingux and bingux-greeter-export into the
      `greeter` account's user manager. Those five units now carry
      `ConditionUser=!greeter` and `ConditionUser=!greetd`. Target: none of the five
      start for `greeter`. Not done here: wireplumber, gnome-keyring and at-spi user
      units still start for it (third-party units, not shipped by this repo).
- [ ] Greeter gsettings readers (fix 4): Theme.qml's accent, colour-scheme and
      `gsettings monitor` processes now run only outside greeter and kiosk. Target: no
      `gsettings` process in the greeter process list. Baseline not measured.
- [ ] Greeter submit-to-session-bar (fix 4): baseline median 11 s (runs 1, 3, 5 =
      10, 18, 11 s). Target: median 8 s or less over five runs. Expected effect is
      from fewer greeter-side helpers; unmeasured until the next ISO run.
- [ ] QML precompile for the greeter and installer trees: not done. Quickshell loads
      loose `.qml` and this repo has no `qmlcachegen` step. Proposal: measure
      first; a cache step only if `tests/distro-boot.py` shows QML load as the cost.
- [ ] Plymouth to greeter (fix 5): the `greetd.service.d/plymouth.conf` drop-in
      changes nothing on Arch: greetd's own unit already has
      `After=systemd-user-sessions.service plymouth-quit-wait.service` (checked with
      `systemctl show greetd -p After` in the VM). The splash quits before greetd
      starts, so the text console shows for about 13-16 s until Gnoblin's first frame.
- [ ] Re-run `tests/distro-boot.py` on the new ISO with the fixed sign-in wait.
- [ ] Re-run `tests/distro-install.py` on an ISO that contains `bingux-installer`;
      the 2026.10.21 image predates the package and the test cannot pass on it.
- [ ] Installer restart black (ISO 6c65aa4 live, `systemctl reboot`, about 9 VM runs of `exp_reboot.py`,
      frames in /tmp/h2/reboot-*/rec): black 0.8 s (base: restart 60.63 s, black 60.72-61.55 s,
      guest reset 61.96 s). Plymouth's "Bingux OS" splash first shows at about 61.7 s. Cause
      [INFERENCE]: the live greetd (installer compositor) is stopped by shutdown.target
      (`Conflicts=`), which releases DRM master before plymouth-reboot draws. Tried, no
      reproducible gain: reboot.target.d `Wants=plymouth-reboot.service` (black 0.81 s);
      greetd `After=plymouth-reboot.service` (0.82 s); both (0.51 s once, 0.80 s on repeat).
      Not fixed; nothing shipped. Next: keep the compositor's DRM until plymouth draws.
- [ ] Greeter to session black (installed-greeter-1, `flow.mp4`): black 59.14-59.74 s,
      between sign-in submitted (53.9 s) and desktop painted (62.9 s). At 58.6 s the console
      text from the greeter's gnoblin shows, then black, then the session wallpaper at 59.9 s.
      Cause [INFERENCE]: DRM master handoff from the greeter's compositor to the session's
      compositor; no splash is held across it. The plymouth-retain experiments were not run.
      Not fixed. Next: a splash or wallpaper that survives the handoff, or one compositor
      process that takes the session over without releasing the display.

Before/after (ISO 6c65aa4, `tests/distro-installed-greeter.py 3`, stage medians in seconds from `stages.json`):

| Metric                                                                     | Before               | Now                                                        | Target    |
| -------------------------------------------------------------------------- | -------------------- | ---------------------------------------------------------- | --------- |
| Greeter submit-to-session-bar (sign-in submit to desktop painted)          | 11 (runs 10, 18, 11) | 9.0 (9.01 x3)                                              | 8 or less |
| Power on to greeter                                                        | not measured         | 42.8                                                       | -         |
| Greeter shown to desktop painted                                           | not measured         | 19.9                                                       | -         |
| Lock request to lock screen                                                | not measured         | 2.6                                                        | -         |
| Unlock to desktop                                                          | not measured         | 6.2                                                        | -         |
| Logout request to logout done                                              | not measured         | 12.6                                                       | -         |
| Installer restart to guest reset black frames (`tests/distro-handover.py`) | not measured         | 261-263 s (uefi), 297-299 s (uefi-luks), from 255 s (bios) | 0         |
| Black gaps over 0.5 s in greeter recordings                                | not measured         | 5-17 s, 38-40 s, 59 s (x3 runs)                            | 0         |
| Wallpaper jump greeter shown to desktop painted                            | not measured         | 13.1-13.4 s                                                | not gated |

Before/after (ISO e6048dc, one E2E chain run; `tests/distro-installed-greeter.py 3`, `distro-install.py` uefi-luks/uefi/bios, `distro-boot.py`, `distro-handover.py` over all recordings; stage medians in seconds from `stages.json` and `timeline.json`). The "Before" column is 6c65aa4 where it was measured; no start-up numbers exist for 6c65aa4, so the start-up row uses this run's boot timeline.

| Metric                                                                                                    | Before (6c65aa4)     | Now (e6048dc)                                                                                                                          | Target                                                        |
| --------------------------------------------------------------------------------------------------------- | -------------------- | -------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------- |
| Greeter submit-to-session-bar (sign-in submit to desktop painted)                                         | 11 (runs 10, 18, 11) | 9.02 (9.06, 9.01, 9.02)                                                                                                                | 8 or less                                                     |
| Power on to greeter                                                                                       | not measured         | 45.5 (50.1, 44.4, 45.5)                                                                                                                | -                                                             |
| Greeter shown to desktop painted                                                                          | not measured         | 19.9 (19.9, 19.9, 19.9)                                                                                                                | -                                                             |
| Lock request to lock screen                                                                               | not measured         | 2.6                                                                                                                                    | -                                                             |
| Unlock to desktop                                                                                         | not measured         | 6.2                                                                                                                                    | -                                                             |
| Logout request to logout done                                                                             | not measured         | 12.6                                                                                                                                   | -                                                             |
| Installer restart to guest reset (`distro-install.py`)                                                    | not measured         | 8.1 (luks), 11.9 (uefi), 3.4 (bios)                                                                                                    | -                                                             |
| Install page "Installing Bingux" to "Bingux is installed"                                                 | not measured         | 775.5 s (luks), 674.0 s (uefi), 421.9 s (bios)                                                                                         | -                                                             |
| Installer restart to guest reset black frames (`distro-handover.py`)                                      | not measured         | 1262.0-1266.5 s (luks, 4.5 s), 1245.2-1252.9 s (uefi, 7.7 s), 967.9-969.8 s (bios, 1.9 s)                                              | 0                                                             |
| Greeter to session black (`distro-handover.py`)                                                           | not measured         | 1408.3-1412.1 s (luks), 1328.9-1335.6 s (uefi), 1002.1-1003.2 s (bios); installed-greeter 0.9 s, 0.6 s, 0.8 s                          | 0                                                             |
| Black gaps over 0.5 s in installed-greeter recordings                                                     | not measured         | 7.5-9.0, 10.1-17.8, 45.2-47.5, 67.1-67.9 s (run 1); 5.5-18.1, 39.1-40.9, 60.8-61.5 s (run 2); 5.3-18.0, 40.0-41.9, 61.8-62.6 s (run 3) | 0                                                             |
| Wallpaper greeter shown to session first frame (`distro-handover.py`, gated)                              | not measured         | 4.0 (installed-greeter x3): both sides are the blurred twin, the residual is the greeter's scrim                                       | 8 (limit)                                                     |
| Wallpaper jump greeter shown to desktop painted, after the sharp fade-in (`distro-handover.py`, reported) | not measured         | 13.19 / 13.45 / 13.31 (install luks/uefi/bios), 13.30 / 13.34 / 13.27 (installed-greeter x3)                                           | not gated: the sharp wallpaper fades in after the first frame |
| Live desktop bar vs desktop after unlock (boot-test, `distro-handover.py`)                                | not measured         | bar clock box moved; wallpaper jump 25.87                                                                                              | 0                                                             |

Results: `tests/distro-install.py` uefi-luks 24/24, uefi 23/23, bios 24/24; `tests/distro-installed-greeter.py` 9/9 on each of three runs; `tests/distro-boot.py` 16/16; `tests/distro-handover.py` fails on every recording (installer->reboot and greeter->session black checks, black gaps above, and on the boot recording the bar and wallpaper checks). The handover failures reproduce the two open black spans above. The 13.2-13.5 "wallpaper jump" was the greeter against the sharp desktop after its fade-in, not a wallpaper mismatch: the session's first painted frame is the same blurred twin the greeter shows, 4.0 from the greeter on all three installed-greeter runs, so the gated wallpaper check now compares those two frames.

## Shell maintenance

- [x] Build Quickshell into `bingux-shell` and run the shells from the packed
      archive; the installed command names are symlinks to the binary.
- [ ] Port the Python helpers (`shell/bingux/*.py`) to the Rust multicall
      binary `bingux-helper` (`services/helper`), one helper at a time.
      QML runs them as `Helper.command("name", [args])`. Ported: `process-action`.
      Next: GIO and JSON helpers (launch-application, extensions, steam-games,
      session-activity, calendar-events, calendar-launch), then fold microphone,
      camera and control-centre state into `bingux-statusd`, capture and preview
      last. `Python.helper()` and `BINGUX_HELPER_DIR` go when the last file
      goes, with `python-gobject` and friends.
- [x] Replace remaining direct `qs` launches with the installed launcher or an
      explicit `BINGUX_QUICKSHELL` value.
- [x] Move optional Python helpers behind clear feature checks.
- [x] Keep every long-running helper at core limit zero and test crash recovery.
- [ ] Record real hardware evidence for the OSD producer path.

## Shell regression net

- [x] `tests/qmldir-complete.py` (in `make check`): every QML directory has a
      qmldir, every type file is listed (singleton-marked) or allow-listed, and
      every entry points at a file. `--committed` checks HEAD; pass a QML tree
      as an argument to check another tree.
- [x] `tests/lib/shell_source.py`: the one place that locates `shell.qml`
      blocks for splicing tests. A moved anchor fails with a clear message.
- [x] `tests/desktop-baseline.py`: headless sway, production shell, settles on
      two identical frames, then compares the full desktop and the top bar with
      `tests/fixtures/desktop-baseline/`. The clock and CPU/RAM readout are
      masked. Tolerance: 0.2% of pixels, each channel moving by at most 8.
      Run `QML_IMPORT_PATH=build/qml QS_TEST_BIN=build/bingux-shell/quickshell/src/bingux-shell python3 tests/desktop-baseline.py`; add `--update` to
      regenerate the references after an intended visual change.
- [ ] `tests/desktop-baseline.py` top-bar drift (542 px, 1.32%) fails on HEAD too; the reference is stale or the readout is not masked. Pre-existing.
- [ ] `tests/lock-ui.py` volume-key step can fail headless (pipewire Errno 112); it passed on HEAD and on the tree when re-run.

## Extensions

- [x] Discover XDG extension folders with explicit enable state.
- [x] Register QML widgets in the existing desktop layout.
- [x] Preserve placement when an extension is missing or disabled.
- [x] Provide actions, events, shared controls and anchored popups.
- [x] Test preview isolation, unload cleanup and fresh-process placement restore.
- [ ] Add the Home Assistant extension after its server and entity contract is
      chosen.

## Documentation

- [x] Keep the standalone build and install path as the public entry point.
- [x] Keep extension documentation separate from shell implementation details.
- [x] Add a short troubleshooting page for Qt, layer-shell and helper sockets.
- [x] Add a contributor guide with formatting, tests and package checks.

## Installer backend features (plan schema v2)

- [x] F1 storage and system options: xfs root, `ntp`, `root_password`, swap file, zram and swap
      partition (encrypted swap via crypttab). Unit tests in `distro/installer/tests/unit`; matrix
      cases `uefi-xfs`, `uefi-ext4-swapfile`, `uefi-btrfs-zram`, `uefi-luks-ext4-swappart`. Full
      matrix on ISO 1759213 (installer from the working tree overlay): 208 PASS, 0 FAIL.
- [x] F2 BIOS with LUKS2 root (GRUB, unencrypted ext4 `/boot`). Matrix `bios-luks-ext4` reaches
      the LUKS prompt and the greeter on the same run.
- [x] F3 autologin via greetd `initial_session` (installed config, user-disableable). Unit tests in
      `distro/installer/tests/unit/test_configure.py`; matrix case `uefi-ext4-autologin` passes:
      gnoblin runs for the user at boot and greetd keeps the greeter as the default session.
- [ ] F4 `free_space` and `alongside` (blivet shrink: ext4, btrfs, NTFS; os-prober and systemd-boot entries).
- [x] F5 `manual` partitioning (explicit partition list, validated server-side; matrix case `uefi-manual`).

- [x] Graphical install E2E on the ISO built with 6a9ecd7 (2026.10.23): `tests/distro-install.py`
      passes for uefi (23 checks), bios (24) and uefi-luks (24): every page, finished page,
      no installer, no live account, no Arch name, installed boot, greeter, sign-in to desktop.
      Artifacts: distro/out/install-test-{uefi,bios,uefi-luks}.

- [x] Installer and splash redesign (Kieran's review, 2026-10-24). Installer pages are a
      16:9 wide card with lead text, large rows and a full-size time zone map
      (commits 9ff08b3, 5246aa1, 06b1ce3, 68d6d26, 38bbc88, 50b3274). The Plymouth theme
      is a black screen with the Bingux mark, "Bingux OS" and a spinner (f39d09d); seen in
      a full UEFI boot of the ISO (install-test-uefi-luks/live/flow.mp4). ISO 2026.10.24:
      `tests/distro-install.py` passes for uefi (23 ok), bios (24 ok) and uefi-luks (24 ok).
      Not checked: the other page screenshots at 1920x1080 by me, the partitions page and
      the expanded log in a real boot, the Plymouth splash at other resolutions.

## bsm

Packaging, boot and VM test items of the Bingux Session Manager (docs/bsm/packaging.md).
Ticked means shippable: built, run, and the result recorded.

- [x] Frame measurements for fades and slides (`tests/bsm_frames.py`), unit-tested on synthetic
      transitions: `python3 tests/bsm-frames.test.py`, 10 tests.
- [x] Two-display QEMU harness: one virtio-gpu with two heads, `bingux.bsm` through SMBIOS, a frame
      stream per head. Smoke run against the 2026.10.24 image: two connected connectors, 1280x800
      frames on both heads (`tests/bsm-qemu.py --smoke`).
- [ ] `systemd-analyze verify` of the units is clean on an Arch system (verified on a staged tree
      on Fedora only; `bsm-seatd.service` references a man page the host lacks).
- [x] `makepkg` builds `distro/packages/bsm` in the Arch container (three runs; the package is in
      the 2026.10.27 image). Open: the binaries embed `$srcdir` panic paths (makepkg warning).
- [ ] sysusers and tmpfiles apply cleanly on Arch (`systemd-sysusers`, `systemd-tmpfiles --create`).
- [x] polkitd evaluates `50-bsm.rules` and `pkcheck` agrees per action for a seatless `bsm-login`
      session (docs/bsm/packaging.md, Polkit and logind).
- [x] Boot the image with `bingux.bsm`: bsm starts and greetd is skipped. Still to do: boot
      without the parameter and see greetd (the menu entries are bypassed by the harness).
- [x] `bsm-fallback.service` starts greetd when bsm fails for good (seen in the VM with a broken
      bsm: start limit, fallback, greetd and its greeter running). Not repeated with the real bsm.
- [ ] `bsm-set-display-manager enable` and `disable` round trip on an installed system, including
      refusing to replace a foreign display-manager alias.
- [ ] Plymouth handover to bsm without a blank frame (today bsm waits for `plymouth-quit-wait`).
- [ ] `Ctrl+Alt+F3` text console works with bsm running (seatd VT binding).
- [x] Acceptance walkthrough (`tests/bsm-qemu.py`) passes end to end on the rebuilt 2026.10.27
      image without injection: 10 steps, 135 checks (persistent pid, real PAM login, progress
      milestones in order, fade over the greeter, lock, slide-up unlock, switch and back, logout of
      one user, greeter kill, denied and real power off), two displays, transitions slowed to 3 to
      4 s for sampling. Artifacts: distro/out/bsm-test/.
- [ ] `tests/bsm-headless-e2e.py` runs (needs `bsm --backend headless` and the test helper).
- [x] Hot injection into an image works (`tests/bsm-vm-inject.py stage` and
      `tests/bsm-qemu.py --inject`), including the guest `ldd` check; the walkthrough passed
      with injected builds before the final image.
- [ ] Measurements of frame stalls, CPU and GPU use, and switch latency (spec phase 9).
