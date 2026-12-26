//! Bingux patch: the one clock every timer, hover delay, animation step and multi-click window reads.
//!
//! [`now`] is `Instant::now()`, and [`timer`](crate::io::timer::timer) is a real timer, until a test installs a test
//! clock on its thread (the `test-harness` feature, which `bingux-ui`'s `testing` feature turns on). Then [`now`] reads a
//! clock that stands still until the test moves it with [`test::advance`], and a timer fires when the clock has moved past
//! its deadline: a harness that steps the app 16 ms at a time moves every animation, tooltip delay and toast timeout by
//! exactly 16 ms a step, with no sleeping and the same result on an idle machine as on a loaded one. Without the feature
//! nothing of this is compiled: [`now`] is the real clock.
//!
//! Reading the time through `Instant::now()` or `Instant::elapsed()` in code a test drives would mix the two clocks, so
//! the code that uses an instant to measure time between its own events reads [`now`] and [`elapsed`] instead.
//! [`real_now`] is for what must stay real: time spent on another thread, or measured for a person (a frame's cost).

use std::time::{Duration, Instant};

/// The current time: the test clock of this thread if a test installed one, otherwise the real clock.
#[inline]
pub fn now() -> Instant {
    #[cfg(feature = "test-harness")]
    {
        if let Some(at) = test::virtual_now() {
            return at;
        }
    }
    Instant::now()
}

/// The real clock, whatever a test installed: for work measured on another thread or measured for a person.
#[inline]
pub fn real_now() -> Instant {
    Instant::now()
}

/// How long ago `since` was on the clock [`now`] reads (never negative).
#[inline]
pub fn elapsed(since: Instant) -> Duration {
    now().saturating_duration_since(since)
}

#[cfg(feature = "test-harness")]
pub mod test {
    //! The test clock of a thread: installed with [`install`], moved with [`advance`].

    use std::{
        cell::{Cell, RefCell},
        future::Future,
        pin::Pin,
        sync::{Arc, Mutex},
        task::{Context, Poll, Waker},
        time::{Duration, Instant},
    };

    struct Slot {
        /// When it fires, as an offset of the clock.
        deadline: Duration,
        state: Mutex<SlotState>,
    }

    #[derive(Default)]
    struct SlotState {
        waker: Option<Waker>,
        fired: bool,
        dropped: bool,
    }

    thread_local! {
        /// What the thread's clock reads at offset zero: fixed on the first install, so instants from an earlier test
        /// clock of the thread stay before later ones.
        static BASE: Cell<Option<Instant>> = const { Cell::new(None) };
        /// How far the clock has been moved, never reset.
        static OFFSET: Cell<Duration> = const { Cell::new(Duration::ZERO) };
        /// Installs not yet dropped: the clock is the test clock while this is not zero.
        static USERS: Cell<usize> = const { Cell::new(0) };
        static TIMERS: RefCell<Vec<Arc<Slot>>> = const { RefCell::new(Vec::new()) };
    }

    /// Keeps the test clock installed on the thread while it lives.
    #[must_use = "the test clock is only installed while this guard lives"]
    pub struct Installed(());

    /// Makes [`now`](super::now) and [`timer`](crate::io::timer::timer) of this thread follow a clock that only
    /// [`advance`] moves. Installs nest: the clock stays until every guard is dropped.
    pub fn install() -> Installed {
        BASE.with(|base| {
            if base.get().is_none() {
                base.set(Some(Instant::now()));
            }
        });
        USERS.with(|users| users.set(users.get() + 1));
        Installed(())
    }

    impl Drop for Installed {
        fn drop(&mut self) {
            USERS.with(|users| users.set(users.get().saturating_sub(1)));
        }
    }

    /// Whether this thread reads the test clock.
    pub fn active() -> bool {
        USERS.with(Cell::get) > 0
    }

    pub(super) fn virtual_now() -> Option<Instant> {
        if !active() {
            return None;
        }
        let base = BASE.with(Cell::get)?;
        Some(base + OFFSET.with(Cell::get))
    }

    /// Moves the clock by `by` and wakes every timer whose time has come.
    pub fn advance(by: Duration) {
        let offset = OFFSET.with(|offset| {
            offset.set(offset.get() + by);
            offset.get()
        });
        let due: Vec<Arc<Slot>> = TIMERS.with(|timers| {
            let mut timers = timers.borrow_mut();
            let mut due = Vec::new();
            timers.retain(|slot| {
                if slot.state.lock().is_ok_and(|state| state.dropped) {
                    return false;
                }
                if slot.deadline <= offset {
                    due.push(slot.clone());
                    return false;
                }
                true
            });
            due
        });
        for slot in due {
            let waker = {
                let Ok(mut state) = slot.state.lock() else {
                    continue;
                };
                state.fired = true;
                state.waker.take()
            };
            if let Some(waker) = waker {
                waker.wake();
            }
        }
    }

    /// How many timers are waiting for the clock to move.
    pub fn pending_timers() -> usize {
        TIMERS.with(|timers| timers.borrow().len())
    }

    /// A timer of the test clock, when one is installed.
    pub(crate) fn timer(duration: Duration) -> Option<Wait> {
        if !active() {
            return None;
        }
        let deadline = OFFSET.with(Cell::get) + duration;
        let slot = Arc::new(Slot {
            deadline,
            state: Mutex::new(SlotState::default()),
        });
        Some(Wait {
            slot,
            queued: false,
        })
    }

    /// Resolves when the test clock has moved `duration` past where it was when the timer was made.
    pub(crate) struct Wait {
        slot: Arc<Slot>,
        queued: bool,
    }

    impl Future for Wait {
        type Output = ();

        fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
            let due = self.slot.deadline <= OFFSET.with(Cell::get);
            let mut state = self.slot.state.lock().unwrap_or_else(|e| e.into_inner());
            if due || state.fired {
                state.fired = true;
                return Poll::Ready(());
            }
            state.waker = Some(cx.waker().clone());
            drop(state);
            if !self.queued {
                self.queued = true;
                let slot = self.slot.clone();
                TIMERS.with(|timers| timers.borrow_mut().push(slot));
            }
            Poll::Pending
        }
    }

    impl Drop for Wait {
        fn drop(&mut self) {
            if let Ok(mut state) = self.slot.state.lock() {
                state.dropped = true;
                state.waker = None;
            }
        }
    }
}
