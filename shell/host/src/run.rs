//! The program plugin's event loop.
//!
//! A program plugin has one thread, which the SDK dispatches compositor callbacks and timers on. [`start`] builds a
//! [`Shell`] over [`GnoblinStage`], keeps it in a thread-local, and drives it from three things only: a callback queued an
//! event, a [`Waker`](crate::Waker) was woken from another thread, or the one timer the host keeps for
//! [`Shell::next_wake`] fired. Between those the process is asleep in the SDK's dispatch: an idle bar costs no CPU and writes
//! no pixels.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gnoblin::{Gnoblin, Host, LogLevel, Subscription};

use crate::gnoblin_stage::GnoblinStage;
use crate::shell::Shell;

/// The shortest wait the timer is armed for, in milliseconds: a content that is always due is painted once per millisecond
/// at most, never in a tight loop.
const SHORTEST_WAIT_MS: u32 = 1;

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
}

thread_local! {
    /// The plugin's shell. A program has one plugin thread, so a thread-local is the plugin's state.
    static RUNNING: RefCell<Option<Running>> = const { RefCell::new(None) };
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
        running.shell.pump(Instant::now());
        arm(running);
        prepare(running);
    });
}

/// Makes the thread's shared fonts and text engine once, on the second turn: the first turn is the one that shows the plugin's
/// first frame, and a root made later (a menu, a toast) then finds them ready instead of building them inside its own turn.
fn prepare(running: &mut Running) {
    match running.prepared {
        Prepared::After(0) => {
            #[cfg(feature = "embed")]
            bingux_ui::embed::prepare_thread();
            running.prepared = Prepared::Done;
        }
        Prepared::After(turns) => running.prepared = Prepared::After(turns - 1),
        Prepared::Done => {}
    }
}

/// Arms the one timer for the shell's next wake, or removes it when there is none.
fn arm(running: &mut Running) {
    let wake = running.shell.next_wake();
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
    let ms = u32::try_from(wait.as_millis().saturating_add(1))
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
        Err(error) => running.host.log_at(
            LogLevel::Warn,
            &format!("shell: the timer could not be armed: {error}"),
        ),
    }
}

/// Starts the shell of a program plugin: `build` adds the surfaces, then they appear on every output and the loop runs
/// until the compositor stops the plugin.
///
/// # Errors
///
/// A subscription to the compositor was refused.
pub fn start<F>(g: &Gnoblin, build: F) -> gnoblin::Result<()>
where
    F: FnOnce(&mut Shell<GnoblinStage>),
{
    let host = g.host().clone();
    let stage = GnoblinStage::new(g, Rc::new(turn))?;
    let mut shell = Shell::new(stage);
    let poster = host.poster();
    shell.set_notify(Arc::new(move || {
        let _ = poster.post(|_| turn());
    }));
    #[cfg(feature = "embed")]
    crate::follow::start(shell.waker());
    build(&mut shell);
    RUNNING.with(|running| {
        *running.borrow_mut() = Some(Running {
            shell,
            host,
            timer: None,
            prepared: Prepared::After(1),
        })
    });
    RUNNING.with(|running| {
        let mut running = running.borrow_mut();
        if let Some(running) = running.as_mut() {
            running.shell.start(Instant::now());
            arm(running);
        }
    });
    Ok(())
}
