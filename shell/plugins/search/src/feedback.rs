//! The compositor's launch feedback (`LaunchFeedback.qml`): `org.gnoblin.LaunchFeedback.Begin` before an application is asked
//! for and `End` when the launch did not go through, one call after another on a thread of their own.
//!
//! The calls are `gdbus` runs under a 2 s timeout, so a compositor that does not offer the service costs 2 s at most and the
//! answer, success or not, lets the activation go on: the feedback is a courtesy, never a reason not to open something. A host
//! without `gdbus` answers at once.

use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use bingux_shell_host::{LateWaker, Worker};

use crate::model::LAUNCH_TIMEOUT;

/// A call, in the order made.
enum Job {
    Begin { token: String, name: String },
    End { token: String },
}

/// The thread of calls.
pub struct Feedback {
    // The sender is dropped first (fields drop in order), which ends the thread's loop before `thread` waits for it.
    jobs: Sender<Job>,
    done: Arc<Mutex<Vec<String>>>,
    enabled: bool,
    /// The thread, joined when the feedback is dropped, which is when the plugin's generation retires. A `gdbus` call in
    /// progress is given the join wait (its own timeout is 2 s) and then left to finish alone.
    _thread: Option<Worker>,
}

fn call(method: &str, arguments: &[&str]) {
    let mut command = Command::new("timeout");
    command
        .args([
            "2s",
            "gdbus",
            "call",
            "--session",
            "--dest",
            "org.gnoblin.LaunchFeedback",
            "--object-path",
            "/org/gnoblin/LaunchFeedback",
            "--method",
        ])
        .arg(format!("org.gnoblin.LaunchFeedback.{method}"))
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let _ = command.status();
}

impl Feedback {
    /// The thread, waking the shell through `waker` when a `Begin` is answered. With `enabled` false (a session that is not
    /// Gnoblin's) every call is answered at once and nothing is run.
    pub fn start(waker: LateWaker, enabled: bool) -> Self {
        let (jobs, receiver): (Sender<Job>, Receiver<Job>) = channel();
        let done = Arc::new(Mutex::new(Vec::new()));
        let finished = Arc::clone(&done);
        let thread = Worker::spawn(
            "search-feedback",
            || {},
            move |_| {
                for job in receiver {
                    match job {
                        Job::Begin { token, name } => {
                            if enabled {
                                let timeout = (LAUNCH_TIMEOUT.as_millis()).to_string();
                                call("Begin", &[&token, &name, &timeout]);
                            }
                            finished
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .push(token);
                            waker.wake();
                        }
                        Job::End { token } => {
                            if enabled {
                                call("End", &[&token]);
                            }
                        }
                    }
                }
            },
        )
        .ok();
        Self {
            jobs,
            done,
            enabled,
            _thread: thread,
        }
    }

    /// Registers the launch before the application is asked for, so a fast one cannot map first.
    pub fn begin(&self, token: &str, name: &str) {
        let _ = self.jobs.send(Job::Begin {
            token: token.to_owned(),
            name: name.to_owned(),
        });
    }

    /// Ends the feedback of a launch that did not go through.
    pub fn end(&self, token: &str) {
        let _ = self.jobs.send(Job::End {
            token: token.to_owned(),
        });
    }

    /// The tokens whose `Begin` has been answered since the last call.
    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.done.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Whether the calls reach the compositor.
    pub fn enabled(&self) -> bool {
        self.enabled
    }
}
