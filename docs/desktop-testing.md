# Testing the desktop

Bingux has one test framework for the desktop. It starts the real stack (Gnoblin, the Bingux shell and its
services) in a private sandbox, drives it with keyboard and pointer input, and reads the result from the screen,
from Gnoblin's control socket and from the logs. It does not touch the session you are logged in to.

```sh
make test-desktop                       # everything that is not marked slow
make test-desktop-fast                  # only what needs no compositor and no built program
make test-desktop ARGS="session -k dock"
make test-desktop ARGS="-m slow"        # the probes that need a quiet machine
```

`make check` runs `check-static` and `test-desktop-fast` first, then builds and tests the rest. `make check-static`
runs the checks that build nothing. The framework lives in `tests/desktop/`.

## What it proves and what it does not

It proves that, with the Gnoblin, Quickshell and Bingux builds it found (the run writes them to
`stack.json`), a session boots, the shell draws its bar, wallpaper and dock, a client window gets a dock icon,
Settings opens a page and a subpage, a notification is drawn, and a test can type and click. It proves that none of
this reaches your desktop, session bus, home directory or autostart programs.

It does not prove anything that needs hardware or a service the sandbox does not have:

- Rendering is in software on one virtual 1280x720 monitor. Animation smoothness, GPU paths, multiple monitors,
  scaling and monitor hot-plug are not tested. (`--gpu` exposes `/dev/dri` to the session. Only the blur checks of
  `session/test_blur.py` on `--renderer gles` and `--renderer vulkan` need it: see item 12 of "Gnoblin gaps found".)
- There is no PipeWire, NetworkManager, BlueZ, UPower, logind or colord. Audio, networking, Bluetooth, battery,
  suspend and screen recording are not tested here. Settings pages that need them run on the fakes the app
  provides (`BINGUX_SETTINGS_FAKE_*`).
- Input is synthetic: Mutter's RemoteDesktop interface injects key and pointer events. Touch, tablets, libinput
  configuration and real keyboards are not tested.
- The login manager, the greeter and bsm (the session manager) are not started. Their tests need a VM.
- The sandbox shares the host kernel, `/usr` and `/etc` (read-only). It keeps a test from reaching your session;
  it is not a defence against hostile code.

## How a session is isolated

`Session` (`tests/desktop/bxdesktop/session.py`) runs everything inside one bubblewrap sandbox
(`bxdesktop/sandbox.py`, a pure function covered by `fast/test_sandbox.py`):

| Host thing                                 | What the session gets                                                            |
| ------------------------------------------ | -------------------------------------------------------------------------------- |
| Namespaces                                 | New user, mount, PID, IPC, UTS, cgroup and network namespaces (`--unshare-all`)  |
| Network                                    | A loopback only. Abstract sockets, X11 sockets and host services are unreachable |
| Environment                                | Cleared. The session sets every variable itself; nothing is inherited            |
| `WAYLAND_DISPLAY`, `DISPLAY`               | Not set for the compositor. Clients get `bx-0`, Gnoblin's own display            |
| `DBUS_SESSION_BUS_ADDRESS`                 | A private `dbus-daemon` inside the sandbox, with a short list of services        |
| `XDG_RUNTIME_DIR`                          | A directory of the run's temporary root, mounted at `/run/user/UID`              |
| `HOME`                                     | A directory of the run's temporary root. Nothing of your home is visible         |
| `/etc/xdg` (autostart entries)             | An empty tmpfs: no host autostart program can start                              |
| `/usr`, `/etc`, the checkout, the prefixes | Read-only at their own paths                                                     |
| Everything else                            | Not present. `/tmp`, `/var`, `/run` are tmpfs or the run's own directories       |
| Processes                                  | `--die-with-parent`: killing the test run kills the sandbox                      |

The temporary root is a directory under `$BINGUX_TEST_TMP` (default `$TMPDIR`). `stop()` removes it. Logs and
screenshots go to the artefact directory, `build/desktop-test/<run>/desktop/` (or `--artifacts DIR` /
`$BINGUX_TEST_ARTIFACTS`), which holds `bwrap-command.txt` (the exact sandbox command), `stack.json` (which
Gnoblin, Quickshell and Bingux builds ran), `logs/` and `screenshots/`. A test that fails also saves a
`FAILED-<test>.png`.

`session/test_isolation.py` holds the proof. From inside the sandbox it shows that the environment contains only
what the harness set; that decoy values for `WAYLAND_DISPLAY`, `DISPLAY`, `DBUS_SESSION_BUS_ADDRESS`,
`SSH_AUTH_SOCK`, `SWAYSOCK`, `LD_PRELOAD` and others set in the test process do not arrive; that the host Wayland
display and session bus are not reachable (a different device and inode for the runtime directory and bus
socket, a different bus ID, no host services on the bus); that the host home is not visible; that `/etc/xdg` is
empty and no host autostart program is running (Gnoblin's own autostart list is empty on the plugins desktop); that the only network
interface is a loopback; and that writes land only in the run's temporary root. A whole run is bracketed by a
snapshot of the host's desktop processes, which must be unchanged afterwards, with every process of the
session's PID namespace gone and its root removed. `session/test_lifecycle.py` shows that stopping ends every
process, that a failed start leaves nothing behind, and that `SIGKILL` of the test run takes the sandbox with it.

`Session.stop()` ends a session in order, and every wait has a deadline of `STOP_GRACE` seconds (10, times
`BINGUX_TEST_TIMEOUT_SCALE`). It continues (`SIGCONT`) every process in the session's PID namespace, because a stopped
program holds `SIGTERM` pending until it runs again. It terminates (`SIGTERM`) what a test started first: the clients
`spawn` made, with what they started, and any process that is not below the compositor. Then it terminates the
compositor and what is below it, and the sandbox ends when its init has no child left. Whatever survives a wait is
killed and reaped, `nsenter` processes included: a client that `kill -STOP` stopped (as the not-responding tests do)
stops its `nsenter` parent too, which then never reaps its child and used to keep the namespace alive for ever.
`Session.reset()` ends spawned clients the same way.

A process that had to be killed did not end when asked, so it is a process the test left behind: `session.leftover`
holds its PID, `session.leftover_report` describes it, and the session fixtures call `session.assert_ended()`, which
fails the test with that report. `session/test_teardown.py` stops clients in each of these ways and checks both
outcomes.

Every process the harness starts dies with its test (`bxdesktop/procguard.py`). A process is started with `procguard.popen`, which puts
it in its own process group, asks the kernel to kill it when the test process dies (`prctl(PR_SET_PDEATHSIG)` in the child, so a pytest
killed by `SIGKILL` or a timeout takes its loaders and helpers with it) and lists it for an exit hook; the code that started it ends it
in a `finally` with `procguard.terminate` or `terminate_all`, which signal the whole group (a stopped program is woken first, one that
ignores `SIGTERM` is killed after a grace, and the call returns once the group is empty). The kernel's signal follows the thread that
started the child and is not inherited by a child's own children, so a shell loop that runs `dd` writes
`procguard.DIE_WITH_PARENT_PREFIX` before it (the prefix also checks that the shell is still the parent once the signal is set, because
a shell that died first never sends it). The load generators (`load.ColdBusyMachine`, `load.CpuLoad`) end with their `with` block, with
a block that raised, and with a start that failed half way. `fast/test_procguard.py` kills a stand-in for the test process and checks
that nothing it started is left.

## How Gnoblin runs

`gnoblin --config FILE` starts the session, and `GNOBLIN_BACKEND=headless` gives it virtual outputs with no window and no
hardware, whose pictures `grim` reads through `wlr-screencopy`. The harness writes `FILE`
(`~/.config/gnoblin/config.kdl` of the run's home) from a `SessionConfig` (`bxdesktop/kdl.py`): the renderer
(`compositor.renderer`, `software` unless a test or `--renderer` says `gles` or `vulkan`) and the plugins that run. A
bundled plugin is on without a block (`blur`) or opt-in (`safe-areas true`); a native plugin (a library, `cdylib`) is a block with a `path`.
There is no `init.lua`, no Mutter and no devkit window.

A desktop of plugins starts with the bundled plugins off that the installed session switches off: `Session` writes every top-level
`name false` of `gnoblin/bingux.kdl` (`window-frames`, `window-switcher`, `overview`, ...) ahead of the test's own blocks, read by
`kdl.shipped_switches`, so no session test runs a plugin the real session does not and no test keeps a copy of the list. A test that
tests a bundled plugin on purpose turns it on with a block of its own (`Block("window-frames", switch=True)`) and says why; a block of the
same name replaces the switch. A test that rewrites `config.kdl` writes `session.config_text(config)`, which keeps the switches.

Two desktops can run on it:

- `desktop="quickshell"`: the QML shell from `shell/bingux`, started by an `autostart` block that names the three
  launchers the harness writes to the sandbox's `/tmp/bin` (the wallpaper, the shell, the popouts). This is what
  the Quickshell session needed before the shell's surfaces became plugins.
- `desktop="plugins"`: the Gnoblin plugins of `shell/` are the desktop (`shell/plugins/hello` today).

`session/test_installed_session.py` starts Gnoblin on the `config.kdl` and `conf.d/bingux.kdl` that `scripts/install-shell.py --user`
wrote into a scratch config directory, with the plugin libraries from the scratch prefix, and drives every surface with real input
(the header of the file says how to run it: `BINGUX_INSTALLED_PREFIX`, `BINGUX_INSTALLED_CONFIG`, `BINGUX_TEST_PREFIX`, and `-m needs_installed_prefix`, since the default run leaves it out). It is the
test of the file a machine runs, as the other session tests are of one plugin each.

Input is a virtual keyboard (`zwp_virtual_keyboard_v1`: `wtype` for chords, and `tests/lib/virtual-keyboard.c`, one process kept
running, for held keys and for typed text) and a virtual pointer (`zwlr_virtual_pointer_v1`,
`tests/lib/virtual-pointer.c`, which has only the left button and the wheel). Both are clients of the session's socket,
so no host device is involved. The compositor's own socket is the `wayland-N` the harness finds in the runtime directory.

Two kinds of program repeat a held key. A client that follows `wl_keyboard.repeat_info` (Gnoblin says 200 ms of delay and then 40 a
second) repeats it itself: the compositor sends one press and one release. The shell host repeats on a clock of its own, after
500 ms, whatever the compositor says. `wtype` sends a key's press, waits for the compositor, and then sends the release, so on a
machine with more runnable processes than CPUs the key is down for as long as that wait and either kind of program repeats it: the
text a test typed arrives with letters doubled. `Session.type` therefore sends each key as one tap (the press and the release
written together, `wlinput.strokes`), and every session writes `input { keyboard { repeat false } }` (`SessionConfig.key_repeat`,
off by default), which makes the compositor say `repeat_info(0, 200)`. A test of the repeat itself passes
`SessionConfig(key_repeat=True)` (`session/test_typing.py`). `Session.key` still sends a chord through `wtype`.

## The shell session test

`shell/host` (the crate `bingux-shell-host`) is the foundation of the Gnoblin shell: surfaces, popups, effects, motion
and input for a native plugin. It is tested in three tiers (design/shell.md, "Testing"):

| Tier       | Runs                                                        | Command                                                                            |
| ---------- | ----------------------------------------------------------- | ---------------------------------------------------------------------------------- |
| 1 unit     | Geometry, easing, effects, input, damage, placeholder       | `cargo test --manifest-path shell/Cargo.toml -p bingux-shell-host --lib`           |
| 2 contract | The shell on Gnoblin's `FakeCompositor` (`gnoblin-testkit`) | `cargo test --manifest-path shell/Cargo.toml -p bingux-shell-host --test contract` |
| 3 session  | `hello` in a real headless Gnoblin, screenshots, input      | `GNOBLIN_PREFIX=PREFIX tests/desktop/shell-session.sh [--renderer gles]`           |

Plugins are native libraries (`libbingux_shell_<surface>.so`, built as `cdylib`) that record `NEEDED libgnoblin-core.so.1` and
`libgnoblin-std.so.1`: `shell-session.sh` points the link at the Gnoblin prefix (`GNOBLIN_CORE_LIB_DIR`, `GNOBLIN_STD_LIB_DIR`,
`GNOBLIN_SERVICES_LIB_DIR`) and puts `$GNOBLIN_PREFIX/lib` on `LD_LIBRARY_PATH`. Run `cargo test` the same way, with those
variables set, or the test binaries cannot start. The default run is every `session/test_*.py` that is not marked for another stack: a file added to `session/` is in
it with no list to edit. The files that need another stack are marked and left out ("Layout and markers").

Tier 3 on a machine with the tools (a Gnoblin install, Rust, bubblewrap, nsenter, dbus-daemon, grim, wtype, foot, a C
compiler with wayland-scanner, pytest, Pillow and numpy) is that one command. From another machine, into a proxbox box
that has them: `tests/desktop/shell-session-on-box.sh BOX GNOBLIN_PREFIX [--renderer gles]`. It copies the checkout to
the box, runs the command there and brings `environment.txt` (revisions, renderer, kernel), `stack.json`, the logs and
the screenshots back to `build/desktop-test/box-BOX/`. The test (`session/test_host_hello.py`) starts Gnoblin with
`hello`, `safe-areas` and the bundled `blur`, and checks: the plugin runs, the bar is drawn at the top, the pointer
lights its button, a window keeps clear of the reserved room, a click opens the 400x600 popup, and Escape, an outside
click and the popup's last row each close it.

The contract tests assert what pixels cannot show: bands and places of nodes, room reserved, the effect list in paint
order (and its absence of a `program` on the software renderer), timed writes with sampled curves, the keyboard focus and
grab a popup takes and gives back (and does not take back from a window the user chose meanwhile), a debounce of output
changes, and that an idle shell sends no transaction at all.

### The turn budget

Every native plugin's callbacks run on one thread. The host times each turn and logs, always, `shell: slow turn` for a turn whose
CPU time, picture writes apart, passes 5 ms, and `shell: slow write` for a write over 6 ms of CPU time for each million pixels
plus 1 ms (`design/shell.md`, "Native plugins"). Each such line also carries `runnable_wait_us`, `voluntary_switches` and
`forced_switches` of the thread over the turn, so that it can be classified from the log alone, and `first_paints`, the number of nodes
the turn gave their first picture (every `shell-turn` line has `first_paints` too). `BINGUX_SHELL_TIMING=1` logs every
turn that painted (`shell-turn`) and each node's first picture (`shell-first-paint`); a session test sets it unless the run does,
because the judge below needs to know how many turns were timed. `BINGUX_SHELL_TURN_BUDGET_MS` changes the budget for an
experiment. A plugin's entry (the callback Gnoblin makes when it loads the plugin) is a turn of the same thread, so a plugin may time
it with `bingux_shell_host::timed_entry`: over the budget it logs `shell: slow turn ...: entry of <plugin>`, and with
`BINGUX_SHELL_TIMING=1` every entry logs `shell-entry plugin=<plugin> cpu_us=<n>`. The dock does.

A waiting thread is not charged CPU time, so load alone does not inflate a turn. A virtual machine whose host is oversubscribed does:
it takes the virtual CPU from a thread that is running, and the guest charges that time to the thread's `CLOCK_THREAD_CPUTIME_ID`,
wherever in its work the thread happens to be. On the shared build machine (a guest on a node with 68 virtual CPUs given out on 12) a
thread that does 2 ms of work in a burst was charged 61 to 73 ms in about 6% of its bursts at a load of 60 to 90, and 6 to 48 ms in
about 3% of them at a load of 2 to 4, with no run-queue wait, no sleep and no plugin code involved, at nice 0 and nice 10 and from a
second container alike. So a stall's size is not a number to judge on, and a slow turn of 25 or 58 ms may be the machine's.
What tells the machine from the code is repetition: a stall hits turns at random, at a rate the canary below measures on the same
machine in the same minutes, and the longer a turn runs the more often one lands in it (bursts of 2 ms were hit in 6.3%, bursts of 0.1 ms
in 0.03%); a defect is slow again and again on the same kind of turn. The turn judge, `judge_sessions` in `bxdesktop/logs.py`
(`judge_turns` is one session of it), applies this:

- Every session starts a stall canary beside the compositor (`tests/lib/stall-canary.c`, built by `wlinput.build_stall_canary`, started
  through `procguard.popen` so it leads its own process group and dies with the harness). Six threads run bursts and sleep 100 ms
  between them, forever, at the harness's priority. A burst is rounds of what the shell's turns do: map a megabyte of fresh memory,
  write a byte to each of its pages, unmap it ("What the canary does in a burst" below says why). Four threads run bursts of about 2 ms
  of CPU time and two run bursts of about 0.5 ms. The canary writes `canary.log`: one `canary stall` line for each burst charged over
  5 ms of CPU time and a `canary bursts` heartbeat every 8 bursts. That is 8.8% of one CPU on an idle machine (1.1% of 8) and about the
  same work on the loaded build machine, where a sleeping thread wakes 60 ms late and the six threads make 30 bursts a second between
  them; the old canary (one thread, 2 ms of arithmetic, 450 ms) was 0.44%. A stall hits a burst whatever the sleep before it
  (6.3% of 2 ms bursts after a 5 ms sleep, 6.1% after 100 ms, on the build machine), so a long sleep leaves the rate unchanged; what a
  session needs is bursts: see "How many bursts" below. The canary gives the rate of stalls for each millisecond of CPU time, the
  largest stall, and with its two lengths of burst the power of the length at which stalls hit (below), in the same minutes as the
  turns it judges. A session is read with its own canary and no other (the stalls expected for a kind of a run are the sum of each
  session's own), and a rate read off few bursts is taken at its upper 95% bound.
- The timed turns of a log are grouped by kind: the plugin and the part of the turn that the time went to (`render`, `events`,
  `requests`, `reconcile`, `deadlines`, `tick`, `other`, the plugin's entry, a plugin's own named turn such as `sync`, and the picture
  `write`), and a turn that gave a node its first picture (`first_paints` on its line) is the kind `first` whatever else it did. A stall
  lands on a part in proportion to the CPU time the part takes, and a turn is hit more often the longer it runs, so each kind has a number
  of stalls expected: the canary's rate (a burst of 2 ms) scaled to the lengths of the kind's timed turns by the power of the length that
  the canary of the run measured (`measured_exponent`, between 1 and `HAZARD_EXPONENT`, 1.5). A kind
  fails when its turns over the 5 ms budget pass `expected + 3*sqrt(expected) + 2`. A turn of 30 ms that repeats fails, and so does one
  that costs a stall's time every time; a stall alone, or a few spread over many kinds, does not.
- A first picture and an entry happen once for each node and plugin of a session, with no fast siblings to excuse them, so each is a kind
  of its own (`first`, `entry`) and no steady-state turn is credited to it. A kind of few turns cannot use the deviations of the rule
  above. The kinds of first pictures and entries may have as many slow turns as the stalls alone would give in all but a share of runs: the
  largest count whose tail, at the stalls expected for the kind, is over `ONCE_RUN_ALPHA` (2%) divided among the run's once kinds, a
  negative binomial with the dispersion of the kind (`allowed_count` in `logs.py`; see "The false-fail target"). More slow turns than
  that fail the run. The allowance before it was `expected + 3*sqrt(expected) - 1`, never under 0. It allowed no slow turn
  at an expectation under 0.31 stalls, so a kind that expected a few tenths of a stall was failed by a single stall in about
  `expected` of all runs. One run of the 18 OSD sessions at a load of 70 failed on a first picture of the wallpaper that was charged
  70.8 ms of CPU. The wallpaper had 3 first pictures that expected 0.12 stalls, and the OSD's 17 first pictures expected another 0.09,
  so the earlier allowance failed 19 runs in 100 that had no defect. The line of that slow picture shows the machine and not the
  code: the same picture, with the same pixels and the same 99 ms wait for the write, cost 5.9 ms of CPU in another session of the
  run, and the slow one had 7 forced switches and 195 ms in the run queue. At an expectation of 0.05, 0.12, 0.3, 1 and 5 stalls the
  earlier allowance failed 4.9%, 11%, 26%, 1.9% and 1.4% of defect-free runs. The tail allowance (a Poisson tail of 1% for one kind: with the share divided among the kinds and the dispersion it
  is a little different) is 1, 1, 2, 4 and 11 slow turns there and fails 0.12%, 0.7%, 0.4%, 0.4% and 0.6%. Two slow first pictures of 8 ms among two fast ones, in a session of 4,000
  renders, fail; counted with the renders they were two slow turns in 4,004 and passed on the slack. One session has too few first
  pictures and entries for a stall in one of them to say anything, so `shell-budget.py` reports them in each session and fails them
  over the run, where the expectation of every session adds up: a first picture slow in every session of a run, or in one of four,
  fails the run, and one in thirty-three does not. A single slow first picture of a kind that expects under 0.01 stalls fails,
  because stalls alone show one in under the kind's share of runs.
- A kind of 10 timed turns or more that is slow in more than half of them, at least twice, fails whatever its allowance, and so does a
  plugin that is slow in more than half of all its timed turns, at least three, however they divide among its kinds. A kind of fewer
  turns has no majority to speak of: two of three slow, in each of about 15 such kinds of a run (0.3 to 0.9% for each, on the OSD run's
  8 slow of 144 turns at a canary charged in 12%), failed about 5% of runs with nothing wrong, so only its allowance judges it. What the stalls may excuse of a hot kind
  (1,000 timed turns or more) is capped: with the power of the length measured, at the stalls that 1.5 times the measured rate expects
  (never more than the 95% upper bound gives; the 650-burst canary of a 25 s session reads at 1.35 times its rate and is not capped, the
  old canary of about 100 bursts read at 2.4 times at 3%); with it not measured (a canary of one length, or fewer than 30 stalls of a length in the
  run) or the canary of a session having seen fewer than 10 stalls, at 2% of its turns and the slack, whatever the stall rate says: with
  a canary charged in 9% of its bursts the allowance of 5,000 turns of 1 ms is over 3% of them, and a regression of 3% passed before the cap.
- One turn over 1 s of CPU (or twice the largest stall the canary saw) fails on its own: the largest stall in 27,000 bursts was 303 ms.
  Turns over 100 ms (more than one ordinary stall: on the build machine at a load of 90 the canary's bursts were charged 60 to 80 ms in
  most stalls and over 100 ms in 48 of 46,792 bursts, 3.5% of the stalls, two stalls in a row) are counted as a family against the share
  of the canary's stalls that are that big (Wilson upper bound) and the run's total expected stalls, at 1% of runs. A size limit
  adapted to the canary's largest stall failed a defect-free run about one in three: a run has about 8,000 bursts' worth of CPU, so
  0.0085% of bursts over 150 ms is 0.7 turns a run. So does a slow turn whose line
  shows it asleep (on neither a CPU nor the run queue) for more than 100 ms, or for more than 50 ms with more than two voluntary
  switches: a stall leaves no sleep (a canary that never blocks, 7,416 bursts, 369 of them stalls, was asleep for 0.7 ms at most), but the
  machine wakes a thread that blocked briefly late: a turn that blocks for 1 ms (one voluntary switch) was asleep for over 50 ms in 1.18%
  of 7,384 turns, over 100 ms in one, never over 200 ms. A turn asleep for 50 to 100 ms with one or two switches is a slow turn of its kind.
- A session whose canary was charged in more than a quarter of its bursts (20 or more of them) was run on a machine too busy for a verdict
  on 5 ms turns: it is left out, and a run with no session left is inconclusive. `assert_ok` then skips the test and `shell-budget.py`
  exits 77. `shell-session.sh` prints a `SKIPPED` line and exits 77 too when the tests passed, so that a caller that reads only the exit code does not count a run with no verdict as a pass; a test failure keeps its own code.
- A slow turn whose scheduler figures the host could not read (`/proc/thread-self/schedstat` or `getrusage` failing) says `scheduler_unmeasured=1`
  in place of the run-queue wait and the switches, never zeros: zeros would read as a thread that never blocked. A run with such a slow turn
  and no failure is inconclusive (a skip), not a pass. `shell/host/tests/meter_contract.rs` guards the meter's cost in the normal suite: no
  allocation after a thread's first turn, counted by an allocator; the two system calls are checked under `strace` (the file says how).
- `BINGUX_BUDGET_GATE=1` (or `shell-budget.py --strict`, or `strict=True`) is the gate of an idle machine and the old meaning of the
  variable: any turn over the budget fails, no canary excuses it, and a busy canary does not make it inconclusive. The report says how
  many times the canary was charged, so a run that fails it on a machine that was not idle says so. `session.judge_turns()` honours it,
  and so does the tool run by `shell-session.sh`.
- The canary is a separate process: it sees the machine's stalls and not the load the shell itself makes. A stall that the host charges
  to a virtual CPU because the shell burned CPU (a quota, steal that follows the shell's own work) is credited to the machine and widens
  the allowance of the shell's slow turns. The report prints the canary's rate and the shell's own CPU time of each kind, so a run
  whose shell is busy for most of the session is visible in it.
- The verdict prints the canary's rate and the limit, and for each kind with a slow turn its timed turns, its slow turns and the
  stalls expected; a failing kind is named with its slowest turns, so a failure says whether the machine or the code did it.
  `session.judge_turns()` judges a session's log (`test_window_frames.py`, `test_control_centre.py`); `shell-session.sh` runs
  `shell-budget.py` over the artifact directory after the suites, which judges each session and the run as a whole, and fails the run on
  one it fails. The unit tests are `tests/desktop/fast/test_turn_judge.py`.

The turn lines of a session are logged with `BINGUX_SHELL_TIMING=1` (the harness's default for a session; production runs without it and
logs only the slow turns): the judge cannot work without the timed turns, since it counts them for their exposure. What it counts is the
turns that painted or took 0.3 ms of CPU time, so the shorter unpainted turns that are not logged are exposure it does not see, which
makes the expectation lower and the verdict stricter, never more lenient.

A stall hits a turn the more often the longer it runs, and faster than the length: `HAZARD_EXPONENT` is 1.5 (`logs.py`). Beside three
runs on the build machine the same canary with bursts of 0.5 ms was hit in 0.11%, 0.34% and 0.24% of them where its bursts of 2 ms were
hit in 1.0%, 2.7% and 1.2%, and bursts of 0.1 ms were hit in 0.03% where those of 2 ms were hit in 6.3% (a loaded minute). Applied to the 39,322 timed
turns of one `session/test_dock.py` run (gles, 33 tests, a load of 2 to 4; 16 s of CPU time), the model expects 168 stalls at the
canary's measured rate (3.8% of 2 ms bursts: 20 stalls of 5 to 49 ms in 521 bursts); a rate for each millisecond of CPU time expects 311.
The run had 201 turns over the budget. 164 of them were spread over the dock's ticks, renders and writes as the model puts them, 54 to
82 in a kind where it allows 136 to 139. The other 37 were two kinds that repeat, which the judge names: the entry of the dock (13 of
its 33 entries, 5.1 to 10.5 ms, each with 3 to 16 voluntary switches: it waits) and the dock's `requests` turns (24 of 102, 5.2 to 12.1 ms).
`tests/desktop/fast/fixtures/dock-gles-run.json` is that run as the judge read it (`shell-budget.py --summary`), and a unit test judges it.
A second run an hour later, in a quieter minute (a canary of 504 bursts with 5 stalls, 1.0%), had 117 turns over the budget: the same
`requests` turns, 24 of 125 in the same 17 sessions, and 4 slow entries; the other kinds were inside what the rate allows (the dock's
ticks and renders, 38 to 42 of 49 to 54 allowed, are the nearest: at a rate that low the judge is lenient by its upper bound and its three
deviations, and it cannot tell a defect in them from the stalls). The same judge passes a run of `session/test_window_frames.py` (31
sessions, 1,420 timed turns, a canary of 368 bursts with 6 stalls): 3 slow turns, 3 expected; and again in a quiet minute (379 bursts, 8
stalls): none.

### What the canary does in a burst

The first canary did arithmetic, and the dock's turns were slow about twice as often as its rate said (a dock run at a load of 90: 100 slow
renders against 54 expected, 97 slow ticks against 49, 22 slow writes against 9). The rate of a kind of turn is the same for each
millisecond of CPU in kinds of unrelated code: 4.5% of each millisecond in the renders, 5.0% in the ticks, 6.9% in the writes, 3.8% in
`other`, while arithmetic bursts of 0.5 ms were hit in 1.9 to 2.4% of each millisecond whether one every 8 ms or one every 100 ms. What the
shell's turns do that arithmetic does not is touch memory. Bursts of four kinds of work ran side by side for 15 minutes in three threads
each, one every 100 ms, on the build machine at a load of 90 to 100:

| work in a burst                                                  | bursts | charged over 5 ms | for each ms of CPU |
| ---------------------------------------------------------------- | ------ | ----------------- | ------------------ |
| arithmetic, 0.43 ms                                              | 14,595 | 0.71%             | 1.54%              |
| map 1 MiB of fresh memory, write its 256 pages, unmap (0.43 ms)  | 13,956 | 2.24%             | 4.98%              |
| copy 1 MiB between two buffers that were mapped before (0.08 ms) | 14,736 | 0.15%             | 1.51%              |
| 200 `write(2)` calls to `/dev/null` (0.03 ms)                    | 14,728 | 0.03%             | 0.96%              |

Writing to fresh pages is hit 3.2 times as often as arithmetic of the same CPU time, and at the rate of the shell's turns. Copying,
and system calls that map nothing, are hit like arithmetic. So the burst is rounds of the fresh-memory work: of the six threads' bursts
in a run of two minutes at that load, 226 of 2,204 long bursts (1.9 ms) were charged over 5 ms (10.3%) and 35 of 1,325 short ones
(0.48 ms) (2.6%): 5.4 and 5.5% of each millisecond, where the arithmetic canary was hit in 1.4 to 3.4%.

### The power of the length depends on the load

`HAZARD_EXPONENT` was fitted to three runs at a load of 2 to 4 with a few stalls each. At a load of 50 to 90 (the load the shared build
machines have) bursts of 0.5 ms and of 2 ms ran side by side for 20 minutes in four threads each: the 2 ms bursts were charged over 5 ms in
1,507 of 31,851 (4.73%; 904 of them 55 ms or more) and the 0.5 ms bursts in 363 of 33,186 (1.09%; 262 of them 55 ms or more), 4.3 and 3.6
times less for a quarter of the work: a power of 1.05 (0.92 counting the large stalls). The same turns of a session agree. The dock's slow
turns of one run at that load were 0.2% of its 7,200 writes (0.04 ms of CPU each), 1.6% of its 4,667 renders (0.39 ms), 2.4% of its 3,969
ticks (0.51 ms) and 5.4% of its 299 `other` turns (0.92 ms): in proportion to the time of a turn, and 4.1 to 5.8% of each millisecond of CPU
in kinds of unrelated code. The same run judged at a power of 1.0 expects 75 slow renders (75 seen) and 86 slow ticks (95), at 1.5 it
expects 47 and 55. A power that depends on the load cannot be a constant of the judge, so the canary measures it: two of its six threads do
bursts of 0.5 ms (`logs.measured_exponent`: the log of the ratio of the two rates over the log of the ratio of the lengths, at its upper
95% bound, between 1 and 1.5, and 1.5 when the run's canaries saw fewer than 30 stalls of either length). It is measured over the run,
not for each session: a session has two or three stalls of the short bursts. So `shell-budget.py` reads each session at the power its
whole run measured, and a test that judges one session alone reads it at 1.5. In a run of the dock tests (33 sessions, power 1.08) the
session of `test_dragging_the_first_of_three_tiles_past_the_others` had 2,230 renders of 0.42 ms, 47 of them slow (2.1%), with a canary
charged in 10.3% of its bursts. A power of 1.0 expects 47.7 slow renders. At 1.5 a kind of 1,000 timed turns or more may have 2% of its
turns and 2 more slow, which is 46.6, so the session failed on one render.

### The false-fail target

A defect-free run on a loaded machine should fail the statistical rules of the judge in at most 5% of runs (`RUN_FALSE_FAIL_TARGET`).
The rules that count stalls share it, and each threshold is derived from its share:

| Rule                                 | Share of runs                                                                                                                                                            | Threshold                                                                                          |
| ------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------- |
| once kinds (first pictures, entries) | 2% (`ONCE_RUN_ALPHA`), divided by the number of once kinds in the run (a run has about 16)                                                                               | the largest count whose tail at the kind's expected stalls is over the share (`allowed_count`)     |
| turns over 100 ms                    | 1% (`BIG_TURN_RUN_ALPHA`)                                                                                                                                                | the same, at the run's expected stalls times the share of the canary's stalls that are over 100 ms |
| the other kinds                      | about 1% altogether: `expected + 3*sqrt(expected) + 2` fails a Poisson count in 8e-5 of runs at 1 expected stall, 8e-4 at 20 and 1.3e-3 at 200, for about 10 kinds a run | unchanged; it takes no account of over-dispersion, which makes it fail more                        |

2% + 1% + 1% is 4%, under the target. Stalls are over-dispersed: the canary's counts in windows of 1, 10 and 30 s had 1.3, 2.4 and 4.2
times a Poisson count's variance. A rate that drifts between windows makes a count a gamma mixture of Poisson counts, with variance
`mean + v*mean^2`; the excess over the mean fits `v` of 0.09 to 0.25 (3.2 stalls at 37 in 30 s, 1.4 at 12 in 10 s, 0.3 at 1.2 in 1 s),
and `STALL_RATE_VARIANCE` is 0.12, the figure of the 10 s window in which a session's first pictures and entries happen. A kind's
dispersion is `1 + v * sum(e^2) / sum(e)` over its sessions' expectations `e`: 1 for a kind spread thinly over many sessions, more for
one session's own. The idle gate (`BINGUX_BUDGET_GATE=1`) is unchanged: any slow turn fails.

### How many bursts

A stall is not a regular event of the machine. Four canary threads of 2 ms sampled 31,851 bursts in 20 minutes at 26 bursts a second
(4.73% charged over the budget), and in windows of 60 s the rate went from 2.6% to 6.9% (in windows of 25 s from 2.1% to 9.4%): the
variance of the stalls of a window is 1.3 times a binomial's at windows of 1 s, 2.4 at 10 s, 4.2 at 30 s. So a rate measured earlier,
or in another session, says little of this session, which is why each session has its own canary, and why the explanation "a canary of
about 100 bursts sees too few stalls" is half the story. The rest is that the canary was not the problem it looked like: a single thread of
one burst each 452 ms (the old canary, 2,112 bursts in 20 minutes) measured 4.5% beside a single thread of one burst each 40 ms (7,525
bursts, 4.77%), and a stall hits the same turn at a rate that is the same whatever the density. A session's turns were hit uniformly
in time as well: over the 33 sessions of the dock run the number of large stalls in a session's turns was a Poisson count at one rate
per millisecond of CPU (chi-square 31.9 on 32), with no correlation with the previous session's (-0.14) and 0.15 with the sparse canary
of its own session: the canary of 54 to 120 bursts was too coarse to see the 2.6 to 6.9% of its minute.

What a canary needs is a bound on the rate that is close to the rate. For a stall rate of 4.7% of 2 ms bursts, thinning the 20-minute
record of the four threads to the density of a canary and reading it at its upper 95% bound:

| session | bursts a second      | bursts | median upper bound / rate | bound within 1.5 times the rate |
| ------- | -------------------- | ------ | ------------------------- | ------------------------------- |
| 25 s    | 1.8 (the old canary) | 45     | 2.73                      | 4%                              |
| 25 s    | 6                    | 150    | 1.80                      | 25%                             |
| 25 s    | 13                   | 326    | 1.50                      | 49%                             |
| 25 s    | 26                   | 651    | 1.35                      | 96%                             |
| 60 s    | 1.8                  | 108    | 1.96                      | 20%                             |
| 60 s    | 6                    | 359    | 1.47                      | 54%                             |
| 60 s    | 13                   | 782    | 1.31                      | 90%                             |
| 60 s    | 26                   | 1,561  | 1.21                      | 100%                            |

(For a 60 s session at a stall rate of 3% the same sums, binomial and at the Wilson bound, give 170 bursts for a bound 2 times the rate, 517 for 1.5 times and 1,253 for 1.3 times: the 100 bursts of the old canary read it at 2.4 times.) The canary
now makes 18 long bursts a second (4 threads that sleep 100 ms and wake 60 ms late; the table's rows of 13 and 26 a second bracket it),
about 450 in a 25 s session and 1,100 in a 60 s one: a bound about 1.45 and 1.25 times the rate. A thread that sleeps less would make
more bursts on a machine that is not loaded, where the sleep is all there is, and would cost more of its CPU: the sleep is 100 ms so that
an idle machine has 40 bursts a second (8.8% of one CPU).

Removing the stalls needs a change at the node, which this repository does not hold: the hypervisor reporting steal time to the guest
(KVM steal time, with `CONFIG_PARAVIRT_TIME_ACCOUNTING` in the guest kernel) so that the thread's CPU clock excludes stolen time, or
fewer virtual CPUs given out.

A turn's CPU time cannot show a callback that sleeps, and a sleeping callback holds every plugin: Gnoblin strikes a callback at 2 s of
wall time. The host logs `shell: slow callback` for any callback that held the thread for 100 ms of wall time and splits it into
`cpu_us`, `runnable_wait_us` (waiting for a CPU: the machine's load) and `asleep_us` (waiting for anything else: a lock, a join, a
child process, the bus, the disk). The line also carries the kernel's counts for the thread over the callback: `voluntary_switches`
(how often it gave up its CPU of its own accord, which every lock, read and sleep does), `forced_switches` and `major_faults` (page
faults that went to disk). An `asleep_us` of tens of milliseconds with at most two `voluntary_switches` and no `major_faults` is time
the machine took from a thread that hardly blocked (a virtual machine whose host is busy takes it from a thread that is running or
waking, for tens of milliseconds at a time): it is not a wait in the code. When the thread was running, the guest charges the time to
the thread's own clock and it shows in `cpu_us` instead (see the stall canary above). With `BINGUX_SHELL_TIMING=1` (the default of a session test; `watch` starts the watchdog without the turn log) a watchdog thread of the host looks at the
plugin thread every 2 ms while a callback runs and counts the samples that find it asleep by the kernel function it sleeps in: the
`slow callback` line then ends in `slept_in=[S:futex_do_wait=12 D:lock_mm_and_find_vma=3] sample_ms=2 watch_looks=140 watch_gap_ms=4`
(`slept_in` is left out when no sample found it asleep; `watch_looks` and `watch_gap_ms` are the number of looks and the longest time
between two, which tell whether the watchdog ran often enough to see a sleep). A sleep that has lasted 8 ms
logs `shell: slept in callback` with the thread's state, the kernel function, the system call it is inside and the return addresses on
its stack (at most 8 a callback), and `blocked=` names the other threads that were then in uninterruptible sleep (reading the disk,
waiting for the address space's lock) with their stacks. A callback that is still running after 250 ms (`BINGUX_SHELL_STALL_MS`, which
reaches every session of a test run) gets `shell: stalled callback` with the same facts, again every 500 ms.
`tests/desktop/stall-stacks.py <log or directory>` turns the addresses of either line into function names and source lines with
`addr2line`.

The session log policy (`tests/desktop/bxdesktop/logs.py`) fails a test, through `log_report().assert_clean()`, when a callback's
`asleep_us` passes 100 ms, however loaded the machine is, with two exceptions. The first: the thread made at most two voluntary
switches (`MACHINE_SWITCHES`) and read no page from the disk, so the machine took the time (76 of 78 slow callbacks in three runs of
one suite on the shared build machine had two or fewer); a watchdog that looked at least every 25 ms and found such a thread asleep
for 50 ms or more overrides it, because that thread waited. The second: the watchdog looked at least every 25 ms and found the
thread asleep for less than 50 ms. A watchdog that went longer without a look clears nothing. `BINGUX_TEST_SLOW_PROGRAMS=name:ms,...` makes the programs it names
(`fc-list:1500`) wait that long before they run, in every session of the run: a child process that a callback waits for then shows as
time asleep, whatever the load of the machine. `Session(programs={name: script})` puts a script of a test's own first on the session's
`PATH`. `Session(dbus_services={name: text})` puts service files in the session bus's own service directory (`/tmp/dbus-services`), so
a test can have an application that the bus starts when a message goes to its name; its `Exec` runs with the bus's environment, which
has no `WAYLAND_DISPLAY` until the test calls `UpdateActivationEnvironment` as a login does.

- `tests/desktop/shell-turns.py` starts the wallpaper, OSD, notifications, switcher and window tools in one session and drives each
  surface through phases, then reports for each phase and plugin the CPU time of a turn (median, 90th percentile, worst), the
  wall time, the render and picture-write parts and the busy share of the thread:
  `shell-turns.py --renderer software --scale 2 --mode 1920x1080 --out turns.json`.
- `tests/desktop/shell-memory.py` adds the five plugins one at a time to a session and reads `smaps_rollup` of every process of the
  session, idle and after each surface has been used once.

### The turn budget on an idle machine

The shared build machine runs at a load of 20 to 33 on 8 cores and takes CPU time from running threads, so the table below uses
turns from an idle machine: `shell-turns.py` and `shell-budget.py` ran on a 16-core desktop with a load average of 2.0
to 3.4, against release libraries built on the build machine, software renderer, headless session, 1920x1080 at scale 1 and 2 and
3840x2160 at scale 1, all five plugins loaded together. CPU time of the plugin thread (picture writes counted apart):

| Turn                                    | CPU time on the idle machine                                                             |
| --------------------------------------- | ---------------------------------------------------------------------------------------- |
| OSD card repaint                        | 0.4 to 0.6 ms (render 0.1 to 0.2, write 0.02 to 0.06)                                    |
| Switcher strip repaint                  | 0.4 to 1.1 ms (write 0.04 to 0.2)                                                        |
| Toast repaint                           | 1.1 to 1.9 ms median                                                                     |
| A toast arriving                        | 5.0 to 5.7 ms (layout 2.2 ms, paint 0.7 to 5.4 ms): **just over 5 ms** at scale 2 and 4K |
| First card of the OSD                   | 16.6 to 17.4 ms: **over**, render 0.2 ms, the rest is outside render and writes          |
| First window menu or dialog             | 8.7 to 8.9 ms: **over**, render 0.04 ms                                                  |
| Wallpaper picture, 1080p, one tile      | 4.3 to 5.4 ms; write 3.1 to 4.3 ms of it (about 1.9 ms per Mpx)                          |
| Wallpaper picture, 4K, nine paced tiles | six turns of 4.7 to 5.4 ms; each write 2.1 to 3.9 ms                                     |

The first card of the OSD and the first menu of the window tools were over the budget in that table (16.6 to 17.4 ms and 8.7 to
8.9 ms). The causes were found and fixed afterwards; "First roots" below has the numbers.

### First roots

`tests/desktop/first-turns.py` starts the OSD, notifications, switcher and window tools in one headless session, leaves it idle for
four seconds, and triggers each surface's first root once (`--repeat N` repeats the whole session). It prints, for each, the turns
the host logged after the trigger: the thread's CPU time without picture writes (what the 5 ms budget counts), and where it went
(`tick`, `build`, `measure`, and the components that spent the most in render, `components=Name:ms:count`). With
`BINGUX_SHELL_TIMING=1` the host logs every turn that painted or took 0.3 ms of CPU time, so the turn that builds a root and leaves
its first frame to the next is in the list.

Measured on the shared build box (8 cores) at a load average of 21 to 37, release build, software renderer, 1920x1080 at scale 1.
The box takes CPU time from running threads for tens of milliseconds at a time (see "The turn budget"), which a median over 5 runs
mostly avoids and a worst of 5 does not; the gate is `shell-budget.py`, which judges how often a kind of turn is slow against the stalls
the canary measured. First turn,
in ms of CPU time without writes:

| Surface                 | Before: one run, round 1 build | After: median / worst of 5 runs |
| ----------------------- | ------------------------------ | ------------------------------- |
| OSD first card          | 14.4 and 17.2                  | 2.8 / 3.1                       |
| Toast arriving (first)  | 7.2 and 5.3                    | 4.9 / 5.6                       |
| Toast arriving (second) | 3.0 and 3.2                    | 2.6 / 2.8                       |
| Switcher first strip    | 3.6 and 4.0                    | 3.6 / 3.9                       |
| Window menu, first      | 13.5 and 13.3                  | 1.0 / 1.5 (longest turn 2.4)    |
| Display labels          | 1.1 and 1.2                    | 0.9 / 1.0                       |
| First-login card        | 1.6 and 1.8                    | 1.7 / 1.9                       |

Where the time was, found with thread-CPU timers around each step (not guessed):

- The first text measurement of a style took 12 to 15 ms (`AnimatedCount` 15.8 ms of the OSD card; `DeskMenuLayer` 12.7 ms of the
  menu). `text_width` measured with the interface font and then Freya's four system defaults (Ubuntu, Adwaita Sans, Noto Sans,
  Arial), while a label is laid out with the interface font alone when its files are loaded. The text engine looks up each family
  a collection has not seen in fontconfig; taking those four out of the list removed the 12 ms (the layout of the same text in a
  second style, with the families the label uses, took 0.2 to 0.8 ms). A measurement now uses the label's
  own families (`theme::fallback_families`). A new test pins the list.
- `prepare_thread`, run in the plugin's second turn, decoded the interface font's four files: 43 to 61 ms of CPU on the plugin
  thread, for every plugin. The warm-up thread now makes the typefaces and the plugin thread registers them.
- The toast's first turn is the root being built (about 4 ms of CPU: tree build, text layout) plus its frame. A turn that has
  used its 3 ms slice by the time a pane has ticked now leaves that pane's frame to the next turn, once per pane. The toast
  still reaches 5 to 6 ms in some runs on this box.

Still over 5 ms: the first toast, in 1 run of 5 at 5.6 ms, and a median of 4.9 ms that leaves no room on a busy machine. The
tree build and first layout of a toast card are about 4 ms of CPU, and they run in the turn that creates the root, because
`Core::new` pumps the new tree once before it returns. Splitting that pump needs a change in how a root mounts. It is not done.

Images and icons are already decoded off the plugin thread: `ImageViewer` and `SvgViewer` (with `async_rasterization`, which
every glyph, symbolic icon and application icon uses) decode on a worker and hand the finished image to the root, application
icon lookups run on a background thread, and the wallpaper decodes on a host worker. The remaining synchronous SVG is the toast's
timeout ring (16 px, rasterised again every percent). The encoder of tray pixmaps (`pixmap_icon`) used a bitwise CRC; it is table
driven now.

`session/test_first_roots.py` runs the cross-plugin checks in a real compositor:

- while a toast repaints about every 50 ms, the window menu opens for the first time; no gap between two toast turns may exceed
  the usual gap plus the window tools' own turns by more than 15 ms. It measured a longest gap of 57 ms against a usual 49 ms,
  with the window tools' first turns at 1.0, 3.8 and 0.8 ms of wall time;
- the warm-up thread is held for 6 s (`BINGUX_WARM_UP_DELAY_MS`, which pauses only that thread); five plugin calls, each a turn of
  the plugin thread, return in 10 to 20 ms each and the host logs no callback over its budget.

### Memory of the native build

`shell-memory.py --renderer software`, release build, one headless session for each set of plugins, `Pss` from
`/proc/PID/smaps_rollup` of the compositor's process (KiB; the plugins are libraries in it, so a plugin's share is the growth when it
is added). Idle is 6 s after the plugins run; used is after each surface showed a card, a toast, the history and the first-login card once.

| Plugins in the session                      | Compositor Pss idle | Added (idle) | Compositor Pss used | Pss_Anon idle | Pss_File idle |
| ------------------------------------------- | ------------------: | -----------: | ------------------: | ------------: | ------------: |
| none (the compositor, its services running) |              49,825 |            - |              49,820 |        12,456 |        37,369 |
| + wallpaper                                 |              88,694 |       38,869 |              88,687 |        41,196 |        47,498 |
| + OSD                                       |              95,581 |        6,887 |              98,911 |        45,920 |        45,009 |
| + notifications                             |             104,424 |        8,843 |             118,587 |        46,984 |        52,788 |
| + switcher                                  |             113,573 |        9,149 |             129,887 |        48,140 |        60,781 |
| + window tools (all five)                   |             136,498 |       22,925 |             155,291 |        59,232 |        72,614 |

The five plugins add 86.7 MB idle and 105.5 MB after use to the compositor. The preview of the program build (`README-run.txt`
of the devkit preview, `Pss`) had these same five as processes of 56.4, 24.8, 18.9, 17.2 and 26.6 MB: 143.9 MB, with the compositor
at 173.8 MB beside them. The first plugin pays for the text engine and fonts it shares with nothing (38.9 MB for the wallpaper,
which also holds the decoded picture); every plugin library has its own Skia, so the libraries' own pages add up (`Pss_File` 35 MB
more with five). Each plugin also starts a `gsettings monitor` child (about 0.9 MB each) through the host's appearance follower.
The compositor's services process and the session's other processes are not in the table. The machine was shared and
unevenly loaded, so a run is a sample, not a limit.

### Where it stands

Tier 1 (36 tests) and tier 2 (33 tests) pass, and `cargo clippy --all-targets` and `cargo fmt --check` are clean, on a
Debian trixie box with Rust 1.99.1. Tier 3 passes (10 tests) with `--renderer software` and with `--renderer gles` on
Mesa's llvmpipe 25.0.7 (OpenGL ES 3.2), against Gnoblin `05f620cdd` built in release. The bar and the menu in tier 3 are
bingux-ui: `hello` draws a menu button with `bingux_shell_host::embed::EmbedContent`, and the menu it opens is a host popup
made by `EmbedPopups`.

What the GLES run showed: the renderer starts and draws everything the host writes except the blur. The popup's blur
is a `program` effect of 8 passes; on llvmpipe the compositor logged `a shader pass took a strike and is switched off ...
88 ms in a frame, over the 50 ms budget for 3 frames in a row`, so the popup is drawn flat there (a screenshot of the popup
over a window shows the window's text unblurred in both renderers). The software renderer lists no `program` kind, so the
host never writes one there. The blur therefore needs a GPU to be seen; this sandbox cannot show it.

### Measurements

`tests/desktop/shell-measure.py` runs `hello` with `probe true`, `menu-items 16` and `menu-wide true`, opens and closes
the menu 20 times, and prints the plugin's `VmRSS` and per-picture times. The menu is 220x600 logical pixels (the card
does not grow wider than its content allows, so the long labels did not reach 400). The commands, on the box, in
`tests/desktop` (`GNOBLIN_PREFIX` set as for `shell-session.sh`, `BINGUX_SHELL_TARGET` the Cargo target directory):

```sh
shell-measure.py --renderer R --mode 2560x1440 --scale 1 --bar-height 64 --rounds 20   # bar 2560x64, menu 220x600 pixels
shell-measure.py --renderer R --mode 2560x1440 --scale 2 --bar-height 64 --rounds 20   # bar 2560x128, menu 440x1200 pixels
```

What the numbers are: `VmRSS` of the plugin process; `render_us` is the time `Content::render` took for the picture
written, and `layout_us`, `paint_us` and `compare_us` are what the frame spent in the tree's layout, in painting into the
buffer, and in comparing the buffer with the last frame's for damage (`bingux_ui::embed::take_frame_stages`; the layout
is what ran since the last render, including input handling). `after_write` is the time from the end of a render to the
next frame the compositor reported presented (`frame_sequence`), and `compositor_draw_ms` is the compositor's
`frame_last_draw_ms` for that frame. The pictures are bingux-ui frames. `--out FILE` writes the raw JSON of a run, with
`uptime` before and after it.

**The box was never quiet.** It has 8 cores and is shared by other agents' builds; the load average (`uptime`) during
these runs was 17 to 47, so every thread got a fraction of a core and every time below is inflated by an unknown factor.
What the runs can say is the shape: which stage dominates, and how the tail looks under contention. They cannot say what a
menu costs on an idle machine.

One run of 100 rounds each (the menu is opened and closed 100 times; each open writes one picture, its first, which is a
full paint of a new root; the bar's writes are every hover repaint of the button).

| Run                | load average at start → end | Picture       | render ms: median / p90 / p99 / max | layout / paint / compare, median ms | paint p90 ms |
| ------------------ | --------------------------- | ------------- | ----------------------------------- | ----------------------------------- | ------------ |
| software, 1        | 17.7 → 34.0                 | menu 220x600  | 2.9 / 10.4 / 18.2 / 18.2            | 2.3 / 2.8 / 0.04                    | 10.4         |
| software, 1        | same                        | bar 2560x64   | 0.5 / 1.5 / 6.2 / 12.5              | 0.03 / 0.4 / 0.07                   | 0.9          |
| software, 2        | 34.3 → 29.6                 | menu 440x1200 | 15.3 / 21.7 / 39.6 / 39.6           | 4.1 / 13.9 / 0.32                   | 20.6         |
| software, 2        | same                        | bar 2560x128  | 0.9 / 2.2 / 14.0 / 35.7             | 0.03 / 0.7 / 0.17                   | 1.8          |
| gles (llvmpipe), 1 | 30.1 → 30.9                 | menu 220x600  | 3.1 / 15.0 / 30.6 / 30.6            | 1.7 / 3.0 / 0.04                    | 14.9         |
| gles (llvmpipe), 1 | same                        | bar 2560x64   | 0.5 / 1.6 / 7.8 / 27.4              | 0.03 / 0.4 / 0.07                   | 1.2          |
| gles (llvmpipe), 2 | 30.1 → 47.5                 | menu 440x1200 | 15.8 / 48.2 / 177.7 / 177.7         | 1.7 / 15.1 / 0.15                   | 48.0         |
| gles (llvmpipe), 2 | same                        | bar 2560x128  | 0.9 / 4.0 / 14.5 / 64.5             | 0.03 / 0.7 / 0.17                   | 2.8          |

Where the time goes at scale 2 (software, before keeping popup roots, p90 21.7 ms against a 16.7 ms frame): painting the
440x1200 card is 13.9 ms of the 15.3 ms median (91%, and 20.6 of 21.7 at p90); layout is 4.1 ms; the tile compare is
0.3 ms, about 2% of the median. The menu is painted once per open, so each of these is a cold first frame of a new root.
The renderer is Skia's CPU raster (the compositor-side blur is not part of it).

**Keeping a popup's root between opens.** Two changes to that first frame: the interface typefaces were already shared
(below), and now one `FontCollection` per thread serves every root with its paragraph cache on, and `EmbedPopups` keeps
the root of a popup that closed (and the frame it painted) for the next open of any menu of the same window at the same
place. The kept root is pointed at the new menu's content and token (`EmbedRoot::reopen_popup`) and, when the tree
shows what it showed, its first frame is the saved pixels copied back (`EmbedRoot::restore_frame`), not a paint. Roots
are dropped after 60 s unused, at most 4 are kept, and none are kept (and the kept ones dropped) while
`/proc/pressure/memory` reports `some avg10` of 5 or more; the memory-pressure path has not been exercised.

Measured in one sitting, 100 rounds each, alternating the old binary (`base`, the build before this change) and the new
one on the same box, software renderer, 2560x1440; each run's load average (`uptime`) at its start and end is beside
it. The box is shared and the load average was 8 to 36 during these runs on 8 cores, so the runs of one kind differ by
more than a few ms from each other (compare the two `base` rows of a scale); only the size of the change is a result.
The runs were made in this order: base 1, new 1, base 2, new 2, new 2, base 2, new 1, base 1 (`a` first, `b` second).

| Run              | load average, start → end | menu render ms: median / p90 / p99 / max | layout / paint median ms |
| ---------------- | ------------------------- | ---------------------------------------- | ------------------------ |
| base, scale 1, a | 23.5 → 27.7               | 2.38 / 5.86 / 15.48 / 15.48              | 1.56 / 2.35              |
| new, scale 1, a  | 27.7 → 21.3               | 0.04 / 0.06 / 5.38 / 5.38                | 0.01 / 0.00              |
| new, scale 1, b  | 34.8 → 16.3               | 0.04 / 0.06 / 0.16 / 0.16                | 0.01 / 0.00              |
| base, scale 1, b | 15.5 → 12.5               | 2.36 / 4.17 / 10.14 / 10.14              | 1.66 / 2.33              |
| base, scale 2, a | 21.1 → 21.0               | 7.86 / 15.82 / 57.82 / 57.82             | 3.35 / 7.49              |
| new, scale 2, a  | 20.9 → 8.6                | 0.16 / 0.29 / 28.35 / 28.35              | 0.01 / 0.00              |
| new, scale 2, b  | 8.5 → 22.2                | 0.15 / 0.27 / 6.61 / 6.61                | 0.01 / 0.00              |
| base, scale 2, b | 21.9 → 35.9               | 23.51 / 43.35 / 62.49 / 62.49            | 4.69 / 22.89             |

What the table says: with the root kept, the median open costs 0.04 ms at scale 1 and 0.15 ms at scale 2 (the saved
frame is copied back; nothing is laid out or painted), and the p90 is 0.06 and 0.28 ms where it was 4 to 6 and 16 to 43
ms. The p99 and the max of the `new` rows are one sample each. Where they are large (5.4 and 28.4 ms, in the runs whose
first open was counted) they are most likely the run's first open, which still builds and paints a root; where they are
small the first open fell outside the writes the script counts. I did not separate the two. So the first open of a menu
is as slow as it was, and over a 60 Hz frame at scale 2 under this load; every later open is far under it.
The change costs memory: the process is 5 to 7 MiB larger idle (25 to 27 against 31 to 33 MiB; the shared font
collection's paragraph cache is the likely part, not separated) and 5 MiB (scale 1) to 8 to 12 MiB (scale 2) larger after
the first close, which is the kept root and its two frames.

Memory is flat across menus: with roots kept, RSS after the last close with 5, 20, 60 and 150 rounds (software, scale 1)
is 32.0, 32.3, 32.2 and 32.0 MiB (idle 29.5 to 29.7 MiB). Before the typefaces were shared it grew by about 1 MiB per
open and close (37.9, 51.9 and 90.7 MiB after 5, 20 and 60 rounds): a typeface keeps a copy of its font file (0.9 MB for
the interface font) and every popup root made its own, so the copies of dropped roots stayed. The typefaces of the
interface font are now made once per thread (`SharedFonts` in `crates/ui/src/embed/core.rs`). The test
`making_and_dropping_roots_does_not_grow_the_process` fails above 4 MiB for 40 roots; the leak was 35 MiB, it is now 0 KiB.

The session harness was moved from Mutter's devkit, `init.lua` and RemoteDesktop to the start-up above. The Quickshell
scenarios (`session/test_*.py` other than `test_host_hello.py`) have not run: there is no Quickshell build or Bingux prefix
on the box. They skip, naming what is missing, when Quickshell is not found. Known work before they can pass:

- `test_boot` and `test_fullscreen_chrome` call `Session.layers()` or `gnoblinctl monitor list`. This
  Gnoblin has neither; `layers()` raises, and boot readiness is the shell's own IPC. They go with the QML.
- `logs.py` and `hostguard.py` still list `mutter-devkit`.

### Gnoblin gaps found

Found by reading Gnoblin at `05f620cdd` (1 to 9) and by running it (10 to 13); none is worked around except where said.

1. A plugin crate cannot run its plugin in-process against `FakeCompositor`: `gnoblin-core-impl` says nothing outside its
   own tests may depend on it (`src/lib.rs`, `impl-sealed`), and the `gnoblin-fixture-launcher` scenarios are fixed. The
   host therefore runs over a `Stage` trait with two implementations (the SDK, and the fake over `gnoblin-tree-client`).
   The conversion from the SDK's `Effect` and `Pixels` to the wire is only exercised in tier 3.
2. `desks.reserve` is a method of the std object model, not a tree operation, so the fake compositor cannot see it. The
   fake writes the screen's `reserve` list instead; tier 3 has to show `safe-areas` honouring the real call.
3. `NodeEvent` carries no modifier state and no key repeat (`seat.toml`, key events); the host tracks modifier keys and
   repeats at 500 ms / 30 ms, which may differ from the user's setting, and a plugin cannot read the setting
   (`design/shell.md`, "Gnoblin gaps"; Gnoblin issue 922).
4. The cursor is the seat's (`cursor_shape`), not a node's; the host writes it on enter and move and clears it on leave.
5. Every `pixels` write carries all the rows (`Pixels::encode`); damage only limits the GPU upload. A 2560x64 bar is
   655 KB per write. Partial payloads are already listed in design/shell.md.
6. The blur plugin does not look at plugin `buffer` nodes, so the host gives a node its blur as a `program` effect. The
   program is Gnoblin's (`gnoblin::blur::plan`, written with `Effect::blur`), the one the blur plugin and a window's
   `filter` draw; the host keeps no copy of it.
7. `gnoblinctl` has no layer-shell listing and no tree dump, so tier 3 cannot assert node state and reads screenshots.
8. `Host::insert_on_top` gives every unparented window to the root first on each call, so each surface that is made
   touches the windows' order.
9. Touch reaches a node only through a `Seat.grab` with touch scope according to the schema; a plain tap on a `buffer`
   node was not checked, and the host maps `touch_*` events but has not seen one.
10. `gnoblinctl window call ID close` (and `kill`) exits 1 with `unknown-member: this object is not a window, workspace or
output, and this build serves no method on it`, although `--help` lists them. The harness closes a window by sending
    its process SIGTERM (`Session.close_window`).
11. The session's Wayland socket is `gnoblin-wayland.sock` and its IPC socket `gnoblin/ipc.sock`, both in the runtime
    directory; the docs name `WAYLAND_DISPLAY` but not the socket's name. Xwayland needs `/tmp/.X11-unix` to exist.
12. Gnoblin's shader watchdog switches a program off for ten seconds after three frames over 50 ms, and nothing sets that
    budget: there is no `config.kdl` key and no environment variable (`user-shaders false` switches every shader off). A
    CPU rasteriser takes 83 to 188 ms a frame for the blur of a card (llvmpipe under `--renderer gles`, lavapipe under
    `--renderer vulkan`), so the bar and the card are drawn sharp for most of a session there, although the host wrote the
    blur to their nodes. The effect is right: a Gnoblin build that differs only in a 5 s budget passes the bar and card
    checks of `session/test_blur.py` on both renderers. The checks fail after a strike naming the watchdog, and the blur
    is tested on a GPU (`--gpu`).
13. The `presentation_time` of an `ext-image-copy-capture-v1` frame is the compositor's loop iteration count written as
    milliseconds, not a time on `CLOCK_MONOTONIC` (`capture_image_copy.rs`, `complete_image_copy`; Gnoblin issue 918). A
    test that records frames (`bxdesktop/frames.py`) can tell frames apart and order them, and brackets when each was
    presented by its own request and ready times, which is as wide as one turn of the compositor's loop on a busy machine.

## What it needs

| Piece                                              | Used for                                                                     | Set by                                                                                     |
| -------------------------------------------------- | ---------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------ |
| Gnoblin prefix                                     | `bin/gnoblin`, `bin/gnoblinctl`, `libexec/gnoblin-env.sh`                    | `GNOBLIN_PREFIX` (default `/usr/local/lib/gnoblin`, `/usr/lib/gnoblin`)                    |
| Quickshell                                         | The shell                                                                    | `BINGUX_QUICKSHELL`, else the prefix's `bingux-shell`, else `quickshell` or `qs` on `PATH` |
| A Bingux prefix                                    | The native QML plugins (`lib/bingux/qml`), `bingux-statusd`, `bingux-config` | `BINGUX_TEST_PREFIX` (default `build/test-prefix`, `~/.local/share/bingux`)                |
| Cargo target directory                             | Settings, Files, statusd, config                                             | `BINGUX_TEST_CARGO_TARGET` or `CARGO_TARGET_DIR`                                           |
| `bwrap`, `nsenter`, `dbus-daemon`, `grim`, `gdbus` | The sandbox, commands in it, screenshots                                     | `PATH`                                                                                     |
| PyGObject                                          | The input helper (`bxdesktop/inputd.py`)                                     | the system Python                                                                          |
| Pillow, numpy, pytest                              | Screenshots and the runner                                                   | `pip install pytest pillow numpy`                                                          |
| Tesseract (optional)                               | Reading text from the screen (clock, Settings, toasts)                       | `PATH`; tests that need it skip without it                                                 |

The shell's QML and Gnoblin module come from the checkout, so a test exercises the change under review.
Compiled pieces (Quickshell, the QML plugins, the Rust programs) come from whatever build was found, which may be
older than the checkout: read `stack.json`. A missing piece skips the desktop tests and names itself and the
variable that sets it; `--require-desktop` (CI sets it) turns the skip into a failure. A session that does not
start with a complete stack is always a failure.

The Gnoblin prefix of a native-plugin session (`desktop="plugins"`) must be built from the Gnoblin rev pinned in
`shell/Cargo.toml` or a newer one. A prefix from before the node pivot (`pivot_x` and `pivot_y`, which every popup card
sets) refuses the card with `class buffer has no such member pivot_x`, the host drops the card, and each test that
opens a popup waits for it until it times out. `Stack.discover` reads the prefix's core library for those member names
and names the prefix when they are missing, so the run stops at once with the reason. When the shell starts writing a
member of a newer Gnoblin, add its name to `REQUIRED_NODE_MEMBERS` in `bxdesktop/stack.py`.

A busy machine needs longer waits, not different tests: `BINGUX_TEST_TIMEOUT_SCALE=3` triples every
`wait_until`.

## Layout and markers

```text
tests/desktop/
  bxdesktop/            the harness: stack.py, sandbox.py, session.py, inputd.py, imaging.py, logs.py,
                        hostguard.py, keysyms.py, legacy.py
  fast/                 tests of the harness itself        marker: fast
  apps/                 headless app probes                markers: fast, app, slow
  session/              the isolated desktop               markers: needs_gnoblin, and one for the stack it needs
  legacy.toml           where every older script goes (see below)
  conftest.py  pytest.ini
```

| Marker                   | Meaning                                                                                                                   |
| ------------------------ | ------------------------------------------------------------------------------------------------------------------------- |
| `fast`                   | No compositor and no built Bingux program. Runs anywhere with Python, Pillow and numpy                                    |
| `app`                    | Runs a built Bingux app in its headless `--snapshot` mode. Needs the Rust binary                                          |
| `needs_gnoblin`          | Starts an isolated Gnoblin session                                                                                        |
| `needs_quickshell`       | Needs the Quickshell desktop (the QML shell, Quickshell and a Bingux prefix with its QML plugins); not in the default run |
| `needs_lock_build`       | Needs the lock test build and the scripted PAM module that `lock-session.sh` builds and runs; not in the default run      |
| `needs_installed_prefix` | Needs a scratch install of the shell (`BINGUX_INSTALLED_PREFIX`, `BINGUX_INSTALLED_CONFIG`); not in the default run       |
| `qml_removal`            | Tests only a QML surface that a plugin replaces; goes with `shell/bingux` (design/shell.md, QML removal)                  |
| `needs_hardware`         | Can only be verified on a real machine; skipped unless `--hardware` is given                                              |
| `slow`                   | Needs a quiet machine or more than about a minute; deselected unless `-m slow`                                            |

`pytest.ini` leaves out `slow` and the three stack markers (`needs_quickshell`, `needs_lock_build`, `needs_installed_prefix`) by
default, so `tests/desktop/shell-session.sh`, `make test-desktop` and CI take every other `session/test_*.py`. A `-m` argument
replaces that selection: `-m needs_quickshell` runs the Quickshell files (on a machine with that stack), `-m needs_installed_prefix`
the installed session, and `lock-session.sh` passes `-m needs_lock_build` itself. `conftest.py` stops the run when a session test
takes the Quickshell or lock fixtures without the marker, so a test cannot be in the default run by mistake.

| File                                | Markers                           | Why                                                                                                                            |
| ----------------------------------- | --------------------------------- | ------------------------------------------------------------------------------------------------------------------------------ |
| `session/test_boot.py`              | `needs_quickshell`, `qml_removal` | Boots the QML shell and reads its bar, dock and introduction card; `session/test_shell_desktop.py` boots the plugins together  |
| `session/test_fullscreen_chrome.py` | `needs_quickshell`, `qml_removal` | Drives the QML shell's reveal of the bar and dock over a fullscreen window; the plugins have none (`test_shell_desktop.py`)    |
| `session/test_panels.py`            | `needs_quickshell`, `qml_removal` | Opens the QML control centre by IPC; `test_control_centre.py` of the control-centre plugin replaces it. Its other panels moved |
| `session/test_lock.py`              | `needs_lock_build`                | A test build of `bingux-lock` and a scripted PAM stack; `lock-session.sh` builds both and runs it                              |
| `session/test_installed_session.py` | `needs_installed_prefix`          | Runs against a scratch install made for it                                                                                     |

The session tests of the QML shell share one desktop (starting it takes a few seconds). The `desktop` fixture hands it over idle:
no client windows, shell panels closed, the first-run card dismissed, the pointer over bare wallpaper. `plugin_idle` does the same
for the plugins desktop (Gnoblin with `hello` and `safe-areas`): no client windows and the pointer over bare ground. A test that
leaves an error line in the session logs fails at teardown with the line.

`test_input.py`, `test_isolation.py`, `test_lifecycle.py` and `test_settings.py` run on the plugins desktop; what they prove is the
harness's (input, sandbox, start and stop) or the app's, and none of it needs a shell. `Session.place(app_id, x, y, w, h)` puts a
window where a test wants it by a window rule, since a move through `gnoblinctl` is refused while a plugin holds the tree.

## Writing a test

A test of a plugin takes `plugin_stack` (or starts its own `Session`) and is marked `needs_gnoblin` only, so the default run takes it.
The example below uses the Quickshell `desktop` fixture, which is why it also carries `needs_quickshell`.

```python
import pytest

pytestmark = [pytest.mark.needs_gnoblin, pytest.mark.needs_quickshell]


def test_a_terminal_gets_a_dock_icon(desktop):
    client = desktop.launch(["foot", "sleep", "600"], title="foot")   # waits for the window
    apps = desktop.wait_until(lambda: desktop.shell_json("actions", "dock", "list", "", "0")["apps"], 15, "the dock")
    assert apps[0]["id"] == "foot"
    desktop.screenshot("dock")                                         # kept in the artefact directory
```

| Need                    | Call                                                                                                                                     |
| ----------------------- | ---------------------------------------------------------------------------------------------------------------------------------------- |
| Start a program         | `desktop.launch(argv, title=..., env=...)` (waits for its window); `spawn` does not wait; `run` finishes first                           |
| List and manage windows | `desktop.windows()`, `desktop.gnoblinctl("window", "move", id, "20", "60")`; also `layers()`                                             |
| Ask the shell           | `desktop.shell_json("shell", "panel", "search", "status")` (Quickshell IPC, `binguxctl list` names the targets)                          |
| Keys and pointer        | `key("Alt_L", "Tab")`, `type("text")`, `click(x, y)`, `move`, `scroll`, `hover`, `wait_focused`                                          |
| Look                    | `screenshot(name)` keeps a PNG, `capture()` does not; `Screenshot.changed_fraction`, `is_blank`, `distinct_colours`, `find_text`, `text` |
| Every frame of a motion | `frame_recorder()`: `start()`, act, `stop()` returns each presented frame with a bracket of when (`bxdesktop/frames.py`)                 |
| Wait                    | `wait_until(check, timeout, what)`, `settled(region)`; never `sleep` for a result                                                        |
| Logs                    | `log_report(since=cursor).assert_clean()`; add expected lines to `bxdesktop/logs.py` with a reason                                       |

Assert on what a person would see or what the shell reports, not on pixel values of a particular wallpaper.
Compare a region with a screenshot taken before (`changed_fraction`), read text with `find_text`, and keep
coordinates out of tests where a text or a layer geometry can name the place.

A shell card is translucent glass on a GPU renderer (`gles`, `vulkan`) and flat and opaque on the software one, and a card draws no
backdrop of its own: what is behind it shows through. A test that finds a card, or tells it from the screen under it, must
hold on both: do not look for the card's grey fill or its edge against a window that was behind it (the window and the card
differ by a few levels), and do not take a colour seen through the glass for the colour of something the card draws (a window
behind the switcher's strip is tinted, not painted over). Find a card by what differs from the screen before it came, tell the
shadow (the old colour scaled down) from the card, and read a card's text, which is light on both.

Four things the harness has learned the hard way, the first two handled in `Session` and worth knowing:

- Mutter drops the first few key events of a new RemoteDesktop session. The harness sends four harmless Shift taps
  before it hands over.
- A toolkit that is still starting takes the first pointer presses and drops them. `hover(x, y, region)` waits
  until the screen reacts to the pointer; use it before a click on a freshly opened app.
- The moment `capture()` returns is not the moment of the frame it holds: on a busy machine it is 0.1 to 0.5 s later, and latest for
  the first capture of a frame that changed (the GLES renderer's copy). A duration taken between the return of the first capture
  that has the card and the return of the first that has not measured up to 0.4 s less than what was on screen. A test of how long something
  is on show, or how soon it comes up, takes captures of its region back to back from a loop inside the session that stamps each
  with its start and end (`Watch` in `bxdesktop/watch.py`), and reasons with the bounds those stamps give: it was on show at
  least from the end of the first capture that has it to the start of the last, and at most from the start of the capture before
  to the end of the first without it. A motion of a few hundred milliseconds (a window going into the dock) is too short for
  `grim` at all: `frame_recorder()` is a client in the session that asks the compositor for its latest frame again and again
  (`tests/lib/frame-recorder.c`, ext-image-copy-capture-v1), keeps each frame that differs from the one before and brackets
  when it was presented by its own request and ready times (the protocol's own timestamp is not a time, gap 13 below). It
  sees every frame the compositor draws, which on a busy machine is one every 50 to 100 ms, so a test of a motion holds
  every frame to the curve over its bracket and repeats the motion until enough frames fell inside it
  (`session/test_window_state.py`, `seen_in_time`). The same recording holds the first frames of a new window to the place it
  stays at (`shown_where_it_stays`): a frame part of the way through the fade in is read with the difference that counts scaled
  by how much of itself the window shows, so a faint window at its place and a whole one are the same box.
- An effect shorter than a capture (260 ms against a `grim` run of 100 ms or more) is not caught by counting the frames taken in a
  fixed window: how many fall inside it depends on how busy the machine is. `Session.frames_around(action, seconds)` takes frames
  from several threads that start apart, and a test that needs a frame of the effect plays it again until one has it
  (`LAUNCH_ATTEMPTS` in `session/test_search.py`).

A card is right in a frame only when the picture on its node was drawn for the node's size, because the compositor stretches a
picture over its node. Two switches let a test see that. With `BINGUX_SHELL_PROBE=1` the host stamps four pixels near the top left
of every picture it writes with the picture's own width and height (`shell/host/src/probe.rs`); `bxdesktop/smoothness.py` reads
the stamp out of a recorded frame and compares it with the card's rectangle in the same frame, so a frame that shows a picture
drawn for another size is found by what is on screen. With `BINGUX_SHELL_TIMING=1` the host logs each size and picture it writes as
`shell-write turn=N mono_us=T node=ID size=WxH` or `picture=WxH scale=S` (the clock is `CLOCK_MONOTONIC`, the same as the frames'
brackets), and each popup it makes as `shell-popup`. Everything one turn writes leaves in one transaction, so the writes of a turn
are the node as the compositor has it after that turn. `session/test_smoothness.py` runs both over the typing, Control Centre and
dock hover scenarios, writes the numbers to `smoothness-<scenario>.json` in the session's artefacts, and fails on a frame or a turn
where a card's size and picture disagree. Run it with both variables set, `--renderer software|gles`, and
`BINGUX_SMOOTHNESS_SCALE` for the output's scale.

`session/test_surface_motion.py` holds a card's reveal to `ShellPopup.qml`'s curve (160 ms in, 120 ms out, out cubic, scale from 0.9;
`design/motion.md`). `bxdesktop/motion.py` reads the card's opacity and width out of each recorded frame and plays the popup's rules for
the requests the test made (a request in the middle of a motion goes on from the value reached). A frame agrees with the curve when some
moment of its bracket does, with the delay from the request to the first moment of motion fitted for each request: the compositor
starts a card's motion with the card's first picture, which comes tenths of a second after the request on a loaded machine. The
interruption tests (a close in the middle of an open, an open in the middle of a close) search for the wait that puts the second request
in the middle of the first motion, by halving, and say so when no attempt got there. The bar's cards are asked for through
`top-bar::panel` and the desktop menu through the virtual pointer and keyboard written to directly, because `Session.click` and `key`
wait after the event for longer than a motion lasts.

How the numbers are read:

- A frame agrees when the picture's own rectangle, as its stamp places it, lies inside the card's rectangle with the same margin on
  opposite sides. The card's rectangle is everything that differs from the empty screen, so it includes what the compositor draws
  around a node (nothing on GLES, a few pixels on each side in software): the check is on how the margins compare, not on the card's
  rectangle being the picture's.
- A card that fades or scales in its own motion blurs the stamp (at the start of a fade only the stamp shows), so the frames in the
  second after a recorded `note()` are not judged (`frames_in_motion`); a card with no readable stamp at any other time
  (`frames_unreadable_at_rest`) is a picture stretched over its node.
- `turns_out_of_step` counts the turns after which the node's size and picture disagree, over the whole log: a turn that writes a
  picture alone keeps the size an earlier turn gave, so the log is read from the start and the recording's turns are picked after.
- `turn_gap_ms` is the gap between the turns that wrote to the card, pauses included; `burst_gap_ms` is the gaps of 100 ms or less,
  the rhythm of one motion (its median, 90th percentile and spread).

## Log policy

`bxdesktop/logs.py` sorts every log line that looks wrong into one of three classes. `error` fails the test
that was running. `allowed` is expected in this sandbox and carries its reason (no GPU, no PipeWire, no parent
display); it is counted, not dropped. `known` is a real defect that is understood: it does not fail the run, every
run lists it, and an entry that stops matching is reported as stale. There is no rule without a reason.

To see what the compositor and the plugins do in a failing test, run the suite with `GNOBLIN_LOG=debug` (a level for every component, or
`component:level` pairs: Gnoblin's `docs/guides/logging.md`): the variable reaches every session of the run, like `RUST_BACKTRACE` and
`BINGUX_SHELL_TIMING`, and the session's `logs/gnoblin.log` then holds the debug lines.

### A slow log

The harness runs `gnoblin` with its standard output and error going straight to `logs/gnoblin.log`, a file, and no program of the
harness reads either, so the test never waits for its own log. Gnoblin does: the guardian starts the compositor with its standard
error as a pipe that a thread of the guardian reads and writes on to its own standard error, and the compositor's console log writes
each line, from the thread that logs it, to that pipe. When the reader is slow (a loaded machine, a journal that is busy) and the pipe
is full, the write sleeps in `anon_pipe_write`: on the plugin thread that holds every plugin, and the watchdog's `slept in callback`
line names it. A plugin avoids it by logging through `bingux_shell_host::Say` (`design/shell.md`, "Logging from the plugin thread").

To check that no plugin waits for the log, make a prefix whose guardian writes through a slow reader and run a session file against it:

```sh
tests/desktop/slow-log-prefix.sh "$GNOBLIN_PREFIX" /tmp/gnoblin-slow 40000
GNOBLIN_PREFIX=/tmp/gnoblin-slow BINGUX_SHELL_TIMING=watch tests/desktop/shell-session.sh --renderer gles
grep -rh 'slept in callback' "$BINGUX_TEST_ARTIFACTS" | grep -c anon_pipe_write
```

The reader takes 40000 bytes a second and shrinks the pipes to one page, so a session fills them. The count is 0 for a plugin that
never writes to the log on the plugin thread; every other line of the log is unaffected.

## Coverage

Status is what the suites do today. "Covered" names the tests; "partly" says what is missing; "not yet" is work
that can be done with this framework; "hardware" can only be verified on a real machine or in a VM.

| Area                          | Assertion style                                             | Fixture                             | Status             | Where / what is missing                                                                                                                                                                                                 |
| ----------------------------- | ----------------------------------------------------------- | ----------------------------------- | ------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Boot: bar, wallpaper, dock    | Screenshot regions, OCR of the clock, plugin states         | `start` of `test_shell_desktop.py`  | Covered            | `session/test_shell_desktop.py` (replaces `test_boot.py`): one output, bar and dock over the wallpaper, the room they reserve, the clock, the first-login card                                                          |
| Shell panels (bar popups)     | IPC status, screenshot change                               | `desktop`                           | Partly             | `session/test_search.py`, `test_top_bar.py` (calendar, metrics, keyboard menu, tray) and `test_notifications.py` (history) open and close theirs; the control centre is `test_control_centre.py` once its plugin merges |
| Dock                          | IPC list, screenshot of the dock strip                      | `desktop`, `launch`                 | Partly             | `session/test_dock.py`: icon appears, windows counted, icon leaves. Pinning, folders, menus, media, badges, launch errors not yet (legacy `dock-*`)                                                                     |
| Search                        | IPC status, keys                                            | `desktop`                           | Partly             | `session/test_search.py`: Super opens it, Escape closes it, results from a stand-in `bingux-searchd`                                                                                                                    |
| Bar and dock over fullscreen  | Frames, clicks logged by foot                               | `start` of `test_shell_desktop.py`  | Covered            | `session/test_shell_desktop.py`: a fullscreen window covers the bar and dock, not the OSD; another window brings them back. It can open at y=60 under `safe-areas` (gnoblin#898, a race: non-strict xfail)              |
| Settings, in the desktop      | OCR of page text, click, screenshot diff                    | `plugin_stack`, `launch`, fakes     | Partly             | `session/test_settings.py` (plugins desktop with the dock): opens on Network with a dock tile, a row opens the Wi-Fi subpage, Back returns. Other pages, values and saving not yet                                      |
| Settings, headless            | Frame sequences, layout probes                              | `settings_binary` (`--snapshot`)    | Partly             | `apps/`: scroll continuity runs by default; layout stability and page slides are `slow`; the rest of `scripts/` (layout-lint, overflow, state, pixel, copy, focus ring, tooltip) is run by `make check`, not by pytest  |
| Files, Taxonomy               | Same probes as Settings                                     | `--snapshot` binaries               | Not yet            | Covered only by `make check` through `scripts/`                                                                                                                                                                         |
| Notifications                 | D-Bus `Notify`, OCR of the toast                            | `desktop`                           | Partly             | `session/test_notifications.py`: server identity, toast drawn and closed. History, gestures, do-not-disturb, actions, images not yet (legacy `notification-*`)                                                          |
| OSD (volume, brightness)      | Screenshots after a call of the plugin's `osd::show` export | `plugins`                           | Partly             | `session/test_osd.py`: appears, size at scales 1.25 to 2, bar fill, timing, click through; the audio service itself needs PipeWire                                                                                      |
| Audio                         | —                                                           | needs PipeWire                      | Hardware           | No PipeWire in the sandbox. `audio-meter*`, `audio-osd-feedback` are legacy. The one meter the dock and the switcher share is counted by `session/test_sound.py` with a stand-in meter                                  |
| Network, Bluetooth, battery   | —                                                           | needs NetworkManager, BlueZ, UPower | Hardware           | Settings pages run on fakes (headless and in the desktop); real daemons are not reachable by design                                                                                                                     |
| Capture (screenshot, record)  | —                                                           | needs PipeWire and portals          | Not yet / hardware | The capture UI could be driven; recording needs PipeWire. Legacy `capture-*`                                                                                                                                            |
| Window management             | `gnoblinctl window`, geometry, focus                        | `plugin_idle`, `launch`, `place`    | Partly             | `session/test_input.py`: click focus between two windows placed by rules. Snapping and the switcher have their own files                                                                                                |
| Keyboard and pointer input    | Typed text read back from a client                          | `plugin_idle`                       | Covered            | `session/test_input.py`. Real devices, touch and tablets: hardware                                                                                                                                                      |
| Isolation of the framework    | Environment, mounts, namespaces, host process list          | `plugin_idle`, own sessions         | Covered            | `session/test_isolation.py`, `session/test_lifecycle.py`, `fast/test_sandbox.py`, `fast/test_hostguard.py`                                                                                                              |
| Lock screen, greeter          | Headless Sway today                                         | `make check-session`                | Not yet            | Run under Sway by `make check-session`; not on Gnoblin and not in pytest                                                                                                                                                |
| bsm (session manager)         | VM boot                                                     | QEMU                                | Hardware           | Legacy `bsm-*`, `bsm-qemu*`                                                                                                                                                                                             |
| Installer, distribution image | VM boot                                                     | QEMU                                | Hardware           | Legacy `distro-*`, `installer-*`                                                                                                                                                                                        |
| Packaging and install tree    | File lists, staged install                                  | none                                | Legacy             | `install-dependencies.py`, `standalone-install.py`, `rpm-check`: run by `make check`                                                                                                                                    |
| Rendering quality, motion     | Frame timing on a GPU                                       | a real machine                      | Hardware           | Software rendering only here                                                                                                                                                                                            |
| Multi-monitor, HiDPI          | —                                                           | needs more than one output          | Not yet            | One virtual monitor, fixed 1280x720                                                                                                                                                                                     |

## Existing scripts

Every tracked file under `tests/` and `scripts/` is placed in an area of `tests/desktop/legacy.toml` with a fate:
`keep` (a tool, a fixture or a check that is not a desktop test), `fold` (a check with no compositor, to be
collected by pytest), `port` (drives the shell in a nested compositor today, to be rewritten on `Session`) or
`hardware` (needs a VM or a seat). `fast/test_legacy_map.py` fails when a file has no place, so a new loose script
has to be placed, or written as a framework test. `python3 -m bxdesktop.legacy` prints the table; `--list` names
every file. Nothing was deleted: migrating a script means writing its test as a `needs_gnoblin` or `fast` test,
then removing the script and its line here.

`scripts/test-desktop` stays as the way to look at the shell by hand in a nested Sway window. It is not a test and
it uses your Wayland display; automated checks go through `make test-desktop`.

## Observations from the first runs

The first isolated boot and the scenarios found these. None was investigated further here.

- `shell/bingux/TerminalSidebar.qml:973` reads `sidebarCustomise`, an id that no longer exists
  (`ReferenceError`, logged on every boot). The menu falls back to its 272 px minimum width. Listed in `KNOWN_DEFECTS`.
- Closing a window with `gnoblinctl window close` makes Gnoblin log
  `meta_gnoblin_window_effects_set_window_outline: assertion 'CLUTTER_IS_ACTOR(parent)' failed`. Listed in `KNOWN_DEFECTS`.
- The notification centre, opened empty, drew only "No notifications" and "Clear all" over the wallpaper, with no
  panel background (`session/test_panels.py`, notifications; screenshot `notifications-open`).
- `scripts/layout-stability.py` (Settings `mouse` page at 390x800) and `scripts/nav-slide.py` gave different
  verdicts between runs on a machine at load average 45, against a build older than the checkout. They are marked
  `slow`.
- `make lint` with no arguments fails on files nobody touched (ruff, shellcheck, clang-format, shfmt, prettier,
  qmlformat, stylua and rustfmt each report findings), so CI lints the changed lines only.

## CI

`.github/workflows/ci.yml` runs four jobs. `lint` runs the pre-commit hooks on the changed files, `static` runs
`make check-static` and `make test-desktop-fast`, `snapshot` builds Settings with `--features snapshot` and runs
`make test-desktop ARGS=apps`, and `desktop` runs the isolated suite on a self-hosted runner labelled
`bingux-desktop` when the repository variable `BINGUX_DESKTOP_RUNNER` is `true`. GitHub's hosted runners have no
Gnoblin, no patched Quickshell, and on Ubuntu 24.04 block the unprivileged user namespaces bubblewrap needs.

What has been run: the commands of `lint` (with `--from-ref origin/main --to-ref HEAD`) and `static`, locally, and
the workflow file through `actionlint`. What has not: any job on a GitHub runner, the `snapshot` job's package list,
and the `desktop` job. `act` is not installed on the machine that wrote this.

## The lock screen test

`shell/lock` is the lock program (design/shell.md, "Decisions"). Its session test starts a headless Gnoblin with its own lock
screen off (`lock-screen false`), so that the program is the one that draws, and drives it with the virtual keyboard:

```sh
GNOBLIN_PREFIX=PREFIX tests/desktop/lock-session.sh [--renderer gles]
```

The script builds `bingux-lock` with `--features test-pam-dir`, which makes the program read its PAM services from the
directory named by `BINGUX_LOCK_TEST_PAM_DIR`, and compiles `tests/desktop/lock/pam_bxtest.c`, a scripted PAM module with no
PAM headers: it knows a test credential made for the run, can ask for a one-time code with the answer shown, says messages,
counts refusals to `PAM_MAXTRIES`, and stands in for a finger with a file. No account of the machine and no real password
takes part. The program people run is built without that feature, so the environment cannot choose the stack that decides
who may unlock.

Every scenario runs in a Gnoblin session of its own (`start_lock` in `tests/desktop/conftest.py`). A lock outlives the test that
took it: the compositor keeps a session locked when its locker dies, and only the locker's password check unlocks it, so a test
that failed halfway would hand the next one a locked session. Ending the session is the one teardown that does not depend on
what the test did, and the fixture asserts that a scenario starts unlocked. The script also builds `bingux-test-output` (the
way the other session suites plug a second output into a headless Gnoblin; `gnoblinctl` has no verb for it) and `bingux-statusd`
(the answerer of Gnoblin's lock requests), which the tests find in the Cargo target. It builds the `top-bar` plugin too: the
layout tests load it with three `input-sources`, because the lock asks that plugin for the seat's layouts and for a change of
one (`top-bar::keyboard`, `top-bar::keyboard-select`). They use the session's own `gnoblinctl` and the plugin, and read the
layout in use from the seat through the plugin's answer after a click on a menu row and after Super+Space on the lock surface.

`session/test_lock.py` starts the program, which takes the lock itself as any `ext-session-lock-v1` locker does (the desktop's
`bingux-statusd` starts it when the compositor asks for a lock; `gnoblinctl lock` alone covers the outputs with the blank cover
and then refuses a locker), types with `wtype` and reads the compositor's `lock_state` (`gnoblinctl --json status`) and the
program's frames. It proves that the lock covers the output; that a wrong password shows "Authentication failed" in the danger
colour and the right one unlocks and ends the program; that keys typed while locked reach no window behind and the first keys
after the unlock do; that every output is covered and has its field; that killing the program leaves the session locked; that a
one-time code, the stack's limit of tries and a finger work; and that the typed passwords are in no log. The tests that check
state, keys and the process (unlocking, keys, killing, the finger, the logs) do not read a pixel beyond waiting for the first
frame.

### How the lock screen is seen

The compositor refuses every screen capture while the session is locked and never draws a lock surface into one, so `grim`
shows nothing of the lock screen. The test build of `bingux-lock` (`test-pam-dir`) therefore writes its own frames: with
`BINGUX_LOCK_TEST_FRAME_DIR` set it writes the pixels of each buffer it attaches (the bytes it hands the compositor, not a second
render) to that directory as `OUTPUT-SEQUENCE.ppm`, and removes the file of the commit before. The tests read the newest file of
an output (`Screen.capture` in `test_lock.py`). The installed program has no such path: `scripts/check-lock-binary.py` fails a
binary that holds the variable's name. `BINGUX_LOCK_PARITY_DIR` makes `test_the_states_of_the_parity_pairs_are_captured_at_1920_by_1080`
write the screens of one visit to the lock as PNG files for the parity pairs.
