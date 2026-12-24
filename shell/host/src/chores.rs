//! Small jobs a plugin must not do on its thread: writing a preferences file, removing the pictures of a capture that is over.
//!
//! The plugin thread is the one thread every plugin's callbacks share, so a write that waits for a slow disk holds the desktop. A
//! [`Chores`] is one thread of the plugin that runs such jobs one after the other, in the order they were given, so the last write
//! of a file is the one that stays. A job that fails says why in the session log. The jobs are counted ([`Pending`]) from the moment
//! they are given, and the shutdown hook the plugin gets from [`Chores::start`] waits for them (bounded, see [`SHUTDOWN_WAIT`])
//! when the session ends, so a choice made a moment before logout still reaches the disk.

use std::rc::Rc;
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;

use gnoblin::{Host, LogLevel};

use crate::log::Say;
use crate::worker::{Pending, SHUTDOWN_WAIT, Started, Worker};

/// A job: it says why it failed, when it did.
type Job = Box<dyn FnOnce() -> Result<(), String> + Send>;

/// The thread, and the count of what it was given and has not done.
struct Inner {
    /// Where a job that fails where it is given says why (the plugin thread: [`Say`]), or `None` for chores with no compositor.
    host: Option<Host>,
    /// `None` runs each job at once where it is given.
    queue: Option<Sender<(Job, Started)>>,
    pending: Pending,
    _worker: Option<Worker>,
}

/// Runs jobs off the plugin thread, in order. Clones share the thread.
#[derive(Clone)]
pub struct Chores {
    inner: Rc<Inner>,
}

impl Chores {
    /// A thread called `name`, and the plugin's shutdown hook that waits for the jobs still queued. A thread that cannot be started
    /// runs each job where it is given, which is slower and not wrong.
    pub fn start(host: &Host, name: &str) -> Self {
        let (queue, jobs) = channel::<(Job, Started)>();
        let poster = host.poster();
        let label = name.to_owned();
        let worker = Worker::spawn(
            name,
            || {},
            move |_| {
                for (job, started) in jobs {
                    if let Err(why) = job() {
                        // `Poster::log_at` is callable from any thread: the line is written here, not by the plugin thread.
                        poster.log_at(LogLevel::Warn, &format!("{label}: {why}"));
                    }
                    drop(started);
                }
            },
        )
        .ok();
        let chores = Self {
            inner: Rc::new(Inner {
                host: Some(host.clone()),
                queue: worker.is_some().then_some(queue),
                pending: Pending::default(),
                _worker: worker,
            }),
        };
        let pending = chores.inner.pending.clone();
        crate::on_shutdown(move || {
            let _ = pending.finished_within(SHUTDOWN_WAIT);
        });
        chores
    }

    /// Chores that run each job at once, on the thread that gives it: for what has no thread to spare, and for a test that looks at
    /// the file the moment after. A failure goes to standard error.
    pub fn inline() -> Self {
        Self {
            inner: Rc::new(Inner {
                host: None,
                queue: None,
                pending: Pending::default(),
                _worker: None,
            }),
        }
    }

    /// Gives `job` to the thread. It runs after the jobs given before it.
    pub fn run(&self, job: impl FnOnce() -> Result<(), String> + Send + 'static) {
        let started = self.inner.pending.begin();
        let job: Job = Box::new(job);
        match self.inner.queue.as_ref() {
            Some(queue) => {
                if let Err(failed) = queue.send((job, started)) {
                    // The thread is gone: do it here.
                    let (job, started) = failed.0;
                    self.do_here(job);
                    drop(started);
                }
            }
            None => {
                self.do_here(job);
                drop(started);
            }
        }
    }

    fn do_here(&self, job: Job) {
        if let Err(why) = job() {
            match &self.inner.host {
                Some(host) => host.say(LogLevel::Warn, &format!("chores: {why}")),
                // No compositor (a test): the only place a failure can go.
                #[allow(clippy::disallowed_macros)]
                None => eprintln!("chores: {why}"),
            }
        }
    }

    /// Waits up to `within` for every job given so far to be done; whether none is left. For a shutdown hook and for a test: it
    /// blocks the thread that calls it.
    pub fn finished_within(&self, within: Duration) -> bool {
        self.inner.pending.finished_within(within)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Instant;

    const ENDS_WITHIN: Duration = Duration::from_secs(30);

    /// Chores on a thread, without a host: what `start` builds, past the logging.
    fn threaded() -> Chores {
        let (queue, jobs) = channel::<(Job, Started)>();
        let worker = Worker::spawn(
            "test-chores",
            || {},
            move |_| {
                for (job, started) in jobs {
                    let _ = job();
                    drop(started);
                }
            },
        )
        .unwrap();
        Chores {
            inner: Rc::new(Inner {
                host: None,
                queue: Some(queue),
                pending: Pending::default(),
                _worker: Some(worker),
            }),
        }
    }

    #[test]
    fn a_job_runs_on_another_thread_and_giving_it_does_not_wait_for_it() {
        let chores = threaded();
        let (started, running) = mpsc::channel();
        let (finish, wait) = mpsc::channel::<()>();
        let (done, ended) = mpsc::channel();
        let caller = std::thread::current().id();
        let begun = Instant::now();
        chores.run(move || {
            let _ = started.send(std::thread::current().id());
            let _ = wait.recv();
            let _ = done.send(());
            Ok(())
        });
        assert!(
            begun.elapsed() < Duration::from_millis(500),
            "giving a job waited for it"
        );
        let on = running.recv_timeout(ENDS_WITHIN).expect("the job runs");
        assert_ne!(on, caller, "the job ran where it was given");
        assert!(!chores.finished_within(Duration::from_millis(20)));
        finish.send(()).unwrap();
        ended.recv_timeout(ENDS_WITHIN).expect("the job ends");
        assert!(chores.finished_within(ENDS_WITHIN));
    }

    #[test]
    fn jobs_run_in_the_order_they_were_given() {
        let chores = threaded();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        for number in 0..20 {
            let seen = std::sync::Arc::clone(&seen);
            chores.run(move || {
                seen.lock().unwrap().push(number);
                Ok(())
            });
        }
        assert!(chores.finished_within(ENDS_WITHIN));
        assert_eq!(*seen.lock().unwrap(), (0..20).collect::<Vec<_>>());
    }

    #[test]
    fn inline_chores_do_the_job_before_run_returns() {
        let chores = Chores::inline();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(false));
        let kept = std::sync::Arc::clone(&seen);
        chores.run(move || {
            *kept.lock().unwrap() = true;
            Ok(())
        });
        assert!(*seen.lock().unwrap());
        assert!(chores.finished_within(Duration::ZERO));
    }
}
