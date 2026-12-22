//! Threads that end with the plugin's generation.
//!
//! A native plugin's library stays mapped after its generation retires (Gnoblin never unmaps one), so a thread left running would
//! not crash; but it would run for the life of the compositor, holding its data, and a reload would start another beside it. So
//! every thread a plugin starts is a [`Worker`]: dropping it sets its [`Stop`], runs its wake-up, and waits for the thread, at
//! most [`JOIN_WAIT`]. The plugin owns its workers in state the shell drops when the generation retires
//! ([`on_shutdown`](crate::on_shutdown)), so a retire stops and joins them all.
//!
//! A worker that blocks in something that cannot be interrupted (a decode of a large picture, a read from a child process) hands
//! `wake` what ends the wait: close the child, drop the sender. A thread that is still busy when the wait is over is left to
//! finish alone: its data is its own and its [`gnoblin::Poster`] refuses work once the generation has retired.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long a retiring generation waits for one thread to finish what it is doing.
pub const JOIN_WAIT: Duration = Duration::from_millis(1500);

/// Waits for `thread` to end, at most `limit`, and answers whether it did. The thread must already have been told to stop: this
/// only waits.
pub fn join_within(thread: JoinHandle<()>, limit: Duration) -> bool {
    let until = Instant::now() + limit;
    while !thread.is_finished() {
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    thread.join().is_ok()
}

/// The flag a worker's loop looks at, and a sleep that ends when it is set.
#[derive(Debug, Default)]
pub struct Stop {
    set: AtomicBool,
    wake: Condvar,
    lock: Mutex<()>,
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

/// A thread that is stopped and joined when dropped.
pub struct Worker {
    stop: Arc<Stop>,
    wake: Option<Box<dyn FnOnce() + Send>>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    /// Starts `body` on a thread named `name`. `wake` runs when the worker is dropped, after the stop is set, to end whatever
    /// the body is blocked in.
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

    /// Whether the thread has ended: dropping the worker then joins it at once.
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
        if let Some(thread) = self.thread.take() {
            let _ = join_within(thread, JOIN_WAIT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn a_dropped_worker_is_stopped_and_joined() {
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
        let started = Instant::now();
        drop(worker);
        assert!(
            finished.try_recv().is_ok(),
            "the thread ended before drop returned"
        );
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn a_wake_up_ends_a_blocking_wait() {
        let (send, receive) = mpsc::channel::<u8>();
        let held = Arc::new(Mutex::new(Some(send)));
        let kept = Arc::clone(&held);
        let worker = Worker::spawn(
            "test-receiver",
            move || {
                kept.lock().unwrap().take();
            },
            move |_| while receive.recv().is_ok() {},
        )
        .unwrap();
        drop(worker);
    }

    #[test]
    fn a_thread_that_cannot_stop_in_time_is_left_behind() {
        let (release, wait) = mpsc::channel::<()>();
        let (started, running) = mpsc::channel();
        let worker = Worker::spawn(
            "test-stubborn",
            || {},
            move |_| {
                let _ = started.send(());
                let _ = wait.recv();
            },
        )
        .unwrap();
        running.recv().unwrap();
        let begun = Instant::now();
        let mut worker = worker;
        let handle = worker.thread.take().unwrap();
        assert!(!join_within(handle, Duration::from_millis(30)));
        assert!(begun.elapsed() < Duration::from_secs(1));
        drop(release);
    }
}
