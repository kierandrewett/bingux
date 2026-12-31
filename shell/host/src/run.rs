//! The native plugin's event loop.
//!
//! Every native plugin's callbacks and timers run on the one plugin thread of the compositor's process (`design/shell.md`,
//! "Native plugins"). Each plugin library has its own copy of this module, so its shell is a thread-local of its own. [`start`] builds a
//! [`Shell`] over [`GnoblinStage`], keeps it in a thread-local, and drives it from three things only: a callback queued an
//! event, a [`Waker`](crate::Waker) was woken from another thread, or the one timer the host keeps for
//! [`Shell::next_wake`] fired. Between those the process is asleep in the SDK's dispatch: an idle bar costs no CPU and writes
//! no pixels.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gnoblin::{Gnoblin, Host, LogLevel, Subscription};

use crate::gnoblin_stage::GnoblinStage;
use crate::log::{self, Say};
use crate::shell::Shell;
use crate::stall;
use crate::timing::{self, Meter, SLOW_CALLBACK};

/// The shortest wait the timer is armed for, in milliseconds: a content that is always due is painted once per millisecond
/// at most, never in a tight loop.
const SHORTEST_WAIT_MS: u32 = 1;

/// How long an idle plugin waits between turns that prepare the thread's text engine.
const PREPARE_RETRY: Duration = Duration::from_millis(50);

struct Timer {
    at: Instant,
    subscription: Subscription,
}

/// Whether the thread's text engine has been prepared (`embed` builds only).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Prepared {
    /// Not yet: it waits for this many more turns, so the turn that shows a plugin's first frame is over before it starts.
    After(u8),
    /// Done, or there is nothing to prepare.
    Done,
}

struct Running {
    shell: Shell<GnoblinStage>,
    host: Host,
    timer: Option<Timer>,
    prepared: Prepared,
    /// Warms the process's font manager and localiser off the plugin thread (`embed` builds); told to stop with the generation.
    _fonts: Option<crate::worker::Worker>,
    /// Looks at the plugin thread while a callback holds it too long (`BINGUX_SHELL_TIMING=1`, [`stall`]).
    _stall: Option<crate::worker::Worker>,
}

thread_local! {
    /// The plugin's shell. Every native plugin shares the one plugin thread, but each library has its own thread-locals, so
    /// this is the plugin's state.
    static RUNNING: RefCell<Option<Running>> = const { RefCell::new(None) };
    /// What the plugin asked to be run when its generation retires, last registered first.
    static SHUTDOWN: RefCell<Vec<Box<dyn FnOnce()>>> = const { RefCell::new(Vec::new()) };
}

/// Runs `work`, a callback of the plugin on the plugin thread, and logs `shell: slow callback` with where its wall time went (on a
/// CPU, in the run queue or asleep) when it held the thread for [`SLOW_CALLBACK`] or more.
pub fn watch<R>(host: &Host, what: &str, work: impl FnOnce() -> R) -> R {
    let _armed = stall::arm();
    let meter = Meter::start();
    let result = work();
    let spent = meter.spent();
    if spent.wall >= SLOW_CALLBACK {
        host.say(
            LogLevel::Warn,
            &format!(
                "shell: slow callback {what} (wall time over {} ms; the compositor strikes one at 2000 ms): {}{}",
                SLOW_CALLBACK.as_millis(),
                spent.line(),
                stall::slept_in(),
            ),
        );
    }
    result
}

/// Runs `hook` on the plugin thread when the plugin's generation retires (a reload, the plugin turned off, the compositor
/// exiting), before the shell is dropped. A plugin puts here whatever must end before its library may be left alone: clearing its
/// thread-locals, and stopping and joining every thread it started ([`Worker`](crate::Worker)). Hooks run last registered first.
pub fn on_shutdown(hook: impl FnOnce() + 'static) {
    SHUTDOWN.with(|hooks| hooks.borrow_mut().push(Box::new(hook)));
}

/// The generation retires: the plugin's hooks run, then the shell and the follower are dropped, which stops what they own.
fn shutdown() {
    let hooks = SHUTDOWN.with(|hooks| std::mem::take(&mut *hooks.borrow_mut()));
    for hook in hooks.into_iter().rev() {
        hook();
    }
    #[cfg(feature = "embed")]
    crate::follow::stop();
    stall::remove();
    let running = RUNNING.with(|running| running.borrow_mut().take());
    if let Some(mut running) = running {
        if let Some(timer) = running.timer.take() {
            let _ = timer.subscription.unsubscribe();
        }
        drop(running);
    }
    // Last: what the shell said while it went is in the queue.
    log::finish();
}

/// Takes one turn of the shell and arms the timer for the next one. A turn that finds the shell busy (a callback fired inside
/// one) is left for the timer: the event is already queued, and the next turn reads it.
fn turn() {
    RUNNING.with(|running| {
        let Ok(mut running) = running.try_borrow_mut() else {
            return;
        };
        let Some(running) = running.as_mut() else {
            return;
        };
        let _armed = stall::arm();
        let whole = Meter::start();
        running.shell.pump(Instant::now());
        let pumped = whole.wall();
        // What the embed layer had to say (a font that did not load) goes to the log with the host's own lines.
        #[cfg(feature = "embed")]
        for text in bingux_ui::embed::take_notes() {
            running.host.say(LogLevel::Warn, &text);
        }
        arm(running);
        let armed = whole.wall();
        prepare(running);
        let spent = whole.spent();
        if spent.wall >= SLOW_CALLBACK {
            running.host.say(
                LogLevel::Warn,
                &format!(
                    "shell: slow callback (wall time over {} ms; the compositor strikes one at 2000 ms): {} pump_us={} arm_us={} prepare_us={}{}",
                    SLOW_CALLBACK.as_millis(),
                    spent.line(),
                    pumped.as_micros(),
                    armed.saturating_sub(pumped).as_micros(),
                    spent.wall.saturating_sub(armed).as_micros(),
                    stall::slept_in(),
                ),
            );
        }
    });
}

/// Makes the thread's shared fonts and text engine once, from the second turn on: the first turn is the one that shows the plugin's
/// first frame, and a root made later (a menu, a toast) then finds them ready instead of building them inside its own turn. The
/// interface font's typefaces come from the warm-up thread ([`warm_fonts`]); a turn that finds them unfinished leaves this to the
/// next, rather than holding the thread for the time the decoding takes.
fn prepare(running: &mut Running) {
    match running.prepared {
        Prepared::After(0) => {
            #[cfg(feature = "embed")]
            let ready = bingux_ui::embed::prepare_thread();
            #[cfg(not(feature = "embed"))]
            let ready = true;
            if ready {
                running.prepared = Prepared::Done;
            }
        }
        Prepared::After(turns) => running.prepared = Prepared::After(turns - 1),
        Prepared::Done => {}
    }
}

/// Arms the one timer for the shell's next wake, or removes it when there is none. While the thread's text engine is not prepared
/// ([`prepare`]) the timer is armed for a retry at the latest, so a plugin that has no content of its own to draw (a frame plugin
/// that waits for its first window) still gets the turns that prepare it, and the first root it makes finds the fonts ready
/// instead of building them inside its callback.
fn arm(running: &mut Running) {
    let mut wake = running.shell.next_wake();
    if running.prepared != Prepared::Done {
        let retry = Instant::now() + PREPARE_RETRY;
        wake = Some(wake.map_or(retry, |at| at.min(retry)));
    }
    if let (Some(at), Some(timer)) = (wake, running.timer.as_ref())
        && timer.at == at
    {
        return;
    }
    if let Some(timer) = running.timer.take() {
        let _ = timer.subscription.unsubscribe();
    }
    let Some(at) = wake else {
        return;
    };
    let wait = at.saturating_duration_since(Instant::now());
    // Whole milliseconds, rounded up: the timer fires at `at`, or up to a millisecond after it, never before. A frame's time is
    // held to a refresh by `Pace::align`, so a millisecond of rounding is all the timer adds.
    let ms = u32::try_from(wait.as_micros().div_ceil(1000))
        .unwrap_or(u32::MAX)
        .max(SHORTEST_WAIT_MS);
    let fired = running.host.after(ms, |_| {
        RUNNING.with(|running| {
            if let Ok(mut running) = running.try_borrow_mut()
                && let Some(running) = running.as_mut()
            {
                running.timer = None;
            }
        });
        turn();
    });
    match fired {
        Ok(subscription) => running.timer = Some(Timer { at, subscription }),
        Err(error) => running.host.say(
            LogLevel::Warn,
            &format!("shell: the timer could not be armed: {error}"),
        ),
    }
}

/// Starts the thread that initialises fontconfig and the localiser for the process, so no turn does (`embed` builds).
fn warm_fonts(host: &Host) -> Option<crate::worker::Worker> {
    #[cfg(feature = "embed")]
    {
        // Said before the thread starts, so that a root mounted in the meantime waits for it, and said again if it never does.
        bingux_ui::embed::expect_warm_up();
        let poster = host.poster();
        let spawned = crate::worker::Worker::spawn(
            "bingux-fonts",
            || {},
            move |_| {
                let meter = Meter::start();
                let mut lap = Meter::start();
                let mut parts = Vec::new();
                let mut roots_waited = std::time::Duration::ZERO;
                bingux_ui::embed::warm_process_caches_with(|part| {
                    let spent = lap.spent();
                    parts.push(format!(
                        "{part}: wall_us={} cpu_us={}",
                        spent.wall.as_micros(),
                        spent.cpu.as_micros()
                    ));
                    if part == "hand-over" {
                        roots_waited = meter.wall();
                    }
                    lap = Meter::start();
                });
                let spent = meter.spent();
                // With `BINGUX_SHELL_TIMING=1`, a line with where the warm-up's time went. Roots wait for the first stage only, up to the
                // hand-over of the text engine; the rest is time nothing waits for. A start is not a warning, so with no timing asked
                // for the host says nothing: the session tests fail on a `shell:` line.
                if timing::mode_from_env() == timing::Mode::Every {
                    // From this thread: `Poster::log_at` is callable from any thread, and the plugin thread has no need to write it.
                    poster.log_at(
                        LogLevel::Info,
                        &format!(
                            "shell-warm-up {} roots_waited_us={} parts=[{}]",
                            spent.line(),
                            roots_waited.as_micros(),
                            parts.join(", ")
                        ),
                    );
                }
            },
        )
        .ok();
        if spawned.is_none() {
            bingux_ui::embed::abandon_warm_up();
        }
        spawned
    }
    #[cfg(not(feature = "embed"))]
    {
        let _ = host;
        None
    }
}

/// Runs `entry`, the callback Gnoblin makes on the plugin thread when it loads the plugin `plugin`, and holds it to the budget of a
/// turn on the thread's CPU clock ([`timing::BUDGET`]): the entry is a turn like any other, and every plugin that loads after this
/// one waits for it. Over the budget it logs `shell: slow turn (...): entry of <plugin>` as a turn does, which the session tests
/// fail on; with `BINGUX_SHELL_TIMING=1` each entry logs `shell-entry plugin=<plugin> cpu_us=<n>` at info level.
pub fn timed_entry<T>(g: &Gnoblin, plugin: &str, entry: impl FnOnce() -> T) -> T {
    let meter = Meter::start();
    let result = entry();
    let cpu = meter.cpu();
    let budget = timing::budget_from_env();
    if cpu > budget {
        g.say(
            LogLevel::Warn,
            &format!(
                "shell: slow turn (budget {} us of cpu, writes apart): entry of {plugin}: cpu_us={} {}",
                budget.as_micros(),
                cpu.as_micros(),
                meter.spent().turn_fields()
            ),
        );
    } else if timing::mode_from_env() == timing::Mode::Every {
        g.say(
            LogLevel::Info,
            &format!("shell-entry plugin={plugin} cpu_us={}", cpu.as_micros()),
        );
    }
    result
}

/// Starts the shell of a native plugin: `build` adds the surfaces, then they appear on every output and the loop runs
/// until the generation retires, when everything the shell and the plugin hold is dropped ([`on_shutdown`]).
///
/// # Errors
///
/// A subscription to the compositor was refused.
pub fn start<F>(g: &Gnoblin, build: F) -> gnoblin::Result<()>
where
    F: FnOnce(&mut Shell<GnoblinStage>),
{
    let mut laps = timing::Laps::begin();
    crate::install::init(g);
    let host = g.host().clone();
    // Before anything logs from the plugin thread (see `log`).
    log::start(&host);
    laps.lap("log");
    let _ = host.on_shutdown(|_| shutdown())?;
    let stage = GnoblinStage::new(g, Rc::new(turn))?;
    let mut shell = Shell::new(stage);
    laps.lap("stage");
    // Before anything builds a root: a root made while this runs waits for it.
    let fonts = warm_fonts(&host);
    laps.lap("fonts");
    let stall = stall::start(&host).map(|(gauge, worker)| {
        stall::install(gauge);
        worker
    });
    laps.lap("stall");
    let poster = host.poster();
    shell.set_notify(Arc::new(move || {
        let _ = poster.post(|_| turn());
    }));
    #[cfg(feature = "embed")]
    crate::follow::start(shell.waker(), &host);
    laps.lap("follow");
    build(&mut shell);
    laps.lap("build");
    RUNNING.with(|running| {
        *running.borrow_mut() = Some(Running {
            shell,
            host: host.clone(),
            timer: None,
            prepared: Prepared::After(1),
            _fonts: fonts,
            _stall: stall,
        })
    });
    RUNNING.with(|running| {
        let mut running = running.borrow_mut();
        if let Some(running) = running.as_mut() {
            running.shell.start(Instant::now());
            laps.lap("shell");
            arm(running);
        }
    });
    laps.lap("arm");
    // The surfaces and the first frames are made in turns of their own: the entry is a turn that every plugin loading after this
    // one waits for.
    let _ = host.poster().post(|_| turn());
    if let Some(line) = laps.line("shell-laps start", timing::LAPS_FLOOR) {
        host.say(LogLevel::Info, &line);
    }
    Ok(())
}
