//! Threads that end with the plugin's generation.
//!
//! A native plugin's library stays mapped after its generation retires (Gnoblin never unmaps one), so a thread left running would
//! not crash; but it would run for the life of the compositor, holding its data, and a reload would start another beside it. So
//! every thread a plugin starts is a [`Worker`]: dropping it sets its [`Stop`] and runs its wake-up, and the thread ends by itself.
//! The plugin owns its workers in state the shell drops when the generation retires ([`on_shutdown`](crate::on_shutdown)), so a
//! retire tells them all to stop.
//!
//! **A drop never waits for the thread.** It runs on the plugin thread, the one thread every plugin's callbacks share, and a
//! callback that waits for a thread (a decode of a large picture, a write to a slow disk, a child process that does not die at
//! once) holds every plugin for as long as that takes. The wake-up must not block either: it ends what the thread is blocked in
//! (kills the child it reads from, drops the sender it receives from, shuts the socket down), and the thread notices. What a thread
//! still has to do when it is told to stop (a queue of writes to finish) it does after the drop has returned: the thread owns its
//! data, and its [`gnoblin::Poster`] refuses work once the generation has retired.
//!
//! **The session ends once.** A reload leaves the process running, so a thread that is still writing finishes by itself. The end of
//! the session does not: the compositor ends the process right after the plugin thread returns. What must reach disk by then is
//! counted in a [`Pending`], and the plugin's shutdown hook waits for it ([`SHUTDOWN_WAIT`] at most), which costs nothing when
//! nothing is queued.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

/// The flag a worker's loop looks at, and a sleep that ends when it is set.
#[derive(Debug, Default)]
pub struct Stop {
    set: AtomicBool,
    /// Set by [`Stop::nudge`], taken by the [`Stop::wait`] that heard it.
    nudged: AtomicBool,
    wake: Condvar,
    lock: Mutex<()>,
}

/// Why a [`Stop::wait`] ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Woken {
    /// The worker was asked to stop.
    Stopped,
    /// Something told the worker to look now ([`Stop::nudge`]).
    Nudged,
    /// The time ran out.
    Elapsed,
}

impl Stop {
    /// Whether the worker was asked to stop.
    pub fn is_set(&self) -> bool {
        self.set.load(Ordering::Acquire)
    }

    /// Asks the worker to stop and wakes its sleep.
    pub fn set(&self) {
        self.set.store(true, Ordering::Release);
        let _held = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        self.wake.notify_all();
    }

    /// Tells a worker that sleeps in [`Stop::wait`] to look now, from any thread. A worker that looked at a file every half second
    /// looks when the plugin is told the file may have changed, and every few seconds besides.
    pub fn nudge(&self) {
        self.nudged.store(true, Ordering::Release);
        let _held = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        self.wake.notify_all();
    }

    /// Sleeps up to `time`, ending early when the worker is asked to stop or nudged.
    pub fn wait(&self, time: Duration) -> Woken {
        let held = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        if !self.is_set() && !self.nudged.load(Ordering::Acquire) {
            let _ = self
                .wake
                .wait_timeout_while(held, time, |_| {
                    !self.is_set() && !self.nudged.load(Ordering::Acquire)
                })
                .unwrap_or_else(PoisonError::into_inner);
        }
        if self.is_set() {
            Woken::Stopped
        } else if self.nudged.swap(false, Ordering::AcqRel) {
            Woken::Nudged
        } else {
            Woken::Elapsed
        }
    }

    /// Sleeps up to `time`; answers true when the worker was asked to stop, at once or meanwhile.
    pub fn sleep(&self, time: Duration) -> bool {
        let held = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        if self.is_set() {
            return true;
        }
        let _ = self
            .wake
            .wait_timeout_while(held, time, |_| !self.is_set())
            .unwrap_or_else(PoisonError::into_inner);
        self.is_set()
    }
}

/// A thread that is told to stop when dropped. The drop does not wait for it (see the module's note).
pub struct Worker {
    stop: Arc<Stop>,
    wake: Option<Box<dyn FnOnce() + Send>>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    /// Starts `body` on a thread named `name`. `wake` runs when the worker is dropped, after the stop is set, to end whatever
    /// the body is blocked in; it runs on the dropping thread, so it must not block (kill a child, close a channel or a socket).
    ///
    /// # Errors
    ///
    /// The thread could not be started.
    pub fn spawn(
        name: &str,
        wake: impl FnOnce() + Send + 'static,
        body: impl FnOnce(&Stop) + Send + 'static,
    ) -> std::io::Result<Self> {
        let stop = Arc::new(Stop::default());
        let seen = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || body(&seen))?;
        Ok(Self {
            stop,
            wake: Some(Box::new(wake)),
            thread: Some(thread),
        })
    }

    /// The worker's stop flag, for the code that wants to tell it early.
    pub fn stop(&self) -> &Arc<Stop> {
        &self.stop
    }

    /// Whether the thread has ended.
    pub fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.set();
        if let Some(wake) = self.wake.take() {
            wake();
        }
        // The thread is left to end alone: dropping its handle detaches it. Waiting here, for a thread that is mid-decode or mid-write,
        // would hold the plugin thread for as long as that takes.
        drop(self.thread.take());
    }
}

/// How long a shutdown hook waits for the writes still in flight ([`Pending::finished_within`]). The compositor gives the plugin
/// thread two seconds to end when the session does, for every plugin's hooks together, and abandons it after that; two plugins
/// wait, so each takes well under half. Nothing waits this long unless a write is really still queued: a hook that finds none
/// returns at once.
pub const SHUTDOWN_WAIT: Duration = Duration::from_millis(600);

/// Writes (to a file, to another program) that a thread of the plugin is still making, so that the shutdown hook can wait for them.
///
/// A retire does not wait for a thread ([`Worker`]'s drop), and the thread finishes what it was told to write by itself: after a
/// reload that is all that is needed, since the process goes on. When the session ends the compositor leaves as soon as the plugin
/// thread has, and a thread still writing dies with the process: a note typed a moment before logout would be lost. So the plugin
/// counts each write from the moment it is queued ([`begin`](Self::begin), on the plugin thread, without waiting) to the moment its
/// thread has made it (the [`Started`] it holds is dropped), and its shutdown hook waits for none to be left
/// ([`finished_within`](Self::finished_within)), once, with a bound. In normal use nothing waits: counting is an atomic add.
#[derive(Clone, Debug, Default)]
pub struct Pending {
    inner: Arc<PendingInner>,
}

#[derive(Debug, Default)]
struct PendingInner {
    count: AtomicUsize,
    lock: Mutex<()>,
    done: Condvar,
}

/// One write in flight: it ends, for [`Pending::finished_within`], when this is dropped.
#[derive(Debug)]
#[must_use = "the write counts as in flight until this is dropped"]
pub struct Started {
    inner: Arc<PendingInner>,
}

impl Pending {
    /// Counts one write as started. Hand the result to the thread that makes the write, and drop it when the write is made.
    pub fn begin(&self) -> Started {
        self.inner.count.fetch_add(1, Ordering::AcqRel);
        Started {
            inner: Arc::clone(&self.inner),
        }
    }

    /// How many writes are in flight.
    pub fn in_flight(&self) -> usize {
        self.inner.count.load(Ordering::Acquire)
    }

    /// Waits up to `within` for every write that was started to be finished; answers whether none is left. For a shutdown hook:
    /// it blocks the thread that calls it.
    pub fn finished_within(&self, within: Duration) -> bool {
        let held = self
            .inner
            .lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (_held, _) = self
            .inner
            .done
            .wait_timeout_while(held, within, |_| self.in_flight() > 0)
            .unwrap_or_else(PoisonError::into_inner);
        self.in_flight() == 0
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        if self.inner.count.fetch_sub(1, Ordering::AcqRel) == 1 {
            // Under the lock, so that a waiter that has seen the count and is about to sleep is asleep when this notifies.
            let _held = self
                .inner
                .lock
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            self.inner.done.notify_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Instant;

    /// How long a test waits for a thread that was told to stop and has nothing in its way: far more than it needs, so that a
    /// loaded machine does not fail it.
    const ENDS_WITHIN: Duration = Duration::from_secs(30);

    #[test]
    fn a_dropped_worker_is_told_to_stop_and_ends_by_itself() {
        let (done, finished) = mpsc::channel();
        let worker = Worker::spawn(
            "test-sleeper",
            || {},
            move |stop| {
                while !stop.sleep(Duration::from_secs(60)) {}
                let _ = done.send(());
            },
        )
        .unwrap();
        drop(worker);
        finished
            .recv_timeout(ENDS_WITHIN)
            .expect("the thread saw the stop and ended");
    }

    #[test]
    fn a_nudge_ends_a_wait_early_and_is_taken_once() {
        let stop = Arc::new(Stop::default());
        assert_eq!(stop.wait(Duration::from_millis(10)), Woken::Elapsed);
        let nudging = Arc::clone(&stop);
        let thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            nudging.nudge();
        });
        let begun = Instant::now();
        assert_eq!(stop.wait(ENDS_WITHIN), Woken::Nudged);
        assert!(begun.elapsed() < Duration::from_secs(20));
        thread.join().unwrap();
        assert_eq!(
            stop.wait(Duration::from_millis(10)),
            Woken::Elapsed,
            "the nudge was taken by the wait that heard it"
        );
        stop.set();
        assert_eq!(stop.wait(ENDS_WITHIN), Woken::Stopped);
    }

    #[test]
    fn a_wake_up_ends_a_blocking_wait() {
        let (send, receive) = mpsc::channel::<u8>();
        let (done, finished) = mpsc::channel();
        let held = Arc::new(Mutex::new(Some(send)));
        let kept = Arc::clone(&held);
        let worker = Worker::spawn(
            "test-receiver",
            move || {
                kept.lock().unwrap().take();
            },
            move |_| {
                while receive.recv().is_ok() {}
                let _ = done.send(());
            },
        )
        .unwrap();
        drop(worker);
        finished
            .recv_timeout(ENDS_WITHIN)
            .expect("closing the channel ended the wait");
    }

    /// A thread in the middle of a decode or a write notices the stop when that is over. Dropping its worker, on the plugin thread,
    /// must not wait for that: it used to wait for up to 1.5 s.
    #[test]
    fn dropping_a_worker_does_not_wait_for_a_thread_that_is_slow_to_stop() {
        let (started, running) = mpsc::channel();
        let (finish, work) = mpsc::channel::<()>();
        let (done, ended) = mpsc::channel();
        let worker = Worker::spawn(
            "test-slow",
            || {},
            move |_| {
                let _ = started.send(());
                let _ = work.recv();
                let _ = done.send(());
            },
        )
        .unwrap();
        running.recv_timeout(ENDS_WITHIN).expect("the thread runs");
        let stop = Arc::clone(worker.stop());

        let begun = Instant::now();
        drop(worker);
        let waited = begun.elapsed();

        assert!(stop.is_set(), "the thread was told to stop");
        assert!(
            ended.try_recv().is_err(),
            "the thread is still busy when the drop returns"
        );
        assert!(
            waited < Duration::from_millis(500),
            "the drop waited {waited:?} for a thread that was busy"
        );
        // Its work is over: it ends by itself.
        finish.send(()).unwrap();
        ended
            .recv_timeout(ENDS_WITHIN)
            .expect("the thread ends once its work is over");
    }

    #[test]
    fn with_no_write_in_flight_the_wait_returns_at_once() {
        let pending = Pending::default();
        let begun = Instant::now();
        assert!(pending.finished_within(ENDS_WITHIN));
        assert!(begun.elapsed() < Duration::from_millis(500));
        drop(pending.begin());
        assert!(
            pending.finished_within(ENDS_WITHIN),
            "a finished write is not waited for"
        );
        assert_eq!(pending.in_flight(), 0);
    }

    /// The wait ends when the thread that makes the write has made it, however long that takes within the bound, and gives up on a
    /// write that is still going when the bound is over.
    #[test]
    fn the_wait_ends_with_the_write_and_gives_up_when_the_bound_is_over() {
        let pending = Pending::default();
        let started = pending.begin();
        assert!(
            !pending.finished_within(Duration::from_millis(20)),
            "a write in flight is not finished"
        );
        assert_eq!(pending.in_flight(), 1);

        let (written, writing) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            writing.recv().unwrap();
            // The write takes a while: the waiter is asleep by now.
            std::thread::sleep(Duration::from_millis(100));
            drop(started);
        });
        let begun = Instant::now();
        written.send(()).unwrap();
        assert!(
            pending.finished_within(ENDS_WITHIN),
            "the wait saw the write end"
        );
        assert!(
            begun.elapsed() >= Duration::from_millis(90),
            "it waited for the write, not for the bound: {:?}",
            begun.elapsed()
        );
        thread.join().unwrap();
    }

    /// Counting a write is for the plugin thread: it never waits for a thread that is writing.
    #[test]
    fn counting_a_write_waits_for_nothing() {
        let pending = Pending::default();
        let first = pending.begin();
        let begun = Instant::now();
        let second = pending.begin();
        assert!(begun.elapsed() < Duration::from_millis(500));
        assert_eq!(pending.in_flight(), 2);
        drop((first, second));
        assert_eq!(pending.in_flight(), 0);
    }
}
