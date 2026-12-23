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

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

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
}
