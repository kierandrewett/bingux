//! The programs the greeter runs, each on a [`Worker`] so that the plugin thread never waits for one: `bingux-session` for the
//! accounts, the sessions, the remembered choice, the biometric probe and the write of a choice, and the timer of the exit.
//! The program's name is the block's setting, so a test names a stand-in.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bingux_shell_host::{LateWaker, Stop, Worker};
use serde_json::Value;

use crate::catalog::{Session, User, parse, twin_of};

/// What a worker found or finished.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Done {
    Users(Vec<User>),
    Sessions(Vec<Session>),
    Recalled {
        user: String,
        session: String,
    },
    /// The biometric methods `user` has (`bingux-session biometrics USER greetd`).
    Biometrics {
        user: String,
        fingerprint: bool,
        face: bool,
    },
    /// The choice was written (or could not be: the session starts either way).
    Remembered,
    /// The exit motion is over.
    Exited,
}

struct Run {
    done: Arc<AtomicBool>,
    _worker: Worker,
}

/// The programs, by the command that starts each.
pub struct Commands {
    session_program: String,
    waker: LateWaker,
    queue: Arc<Mutex<Vec<Done>>>,
    runs: Vec<Run>,
    report: Box<dyn Fn(&str)>,
}

/// What the program printed on its standard output, when it ran and exited well.
fn output(program: &str, args: &[&str]) -> Option<String> {
    let result = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    result
        .status
        .success()
        .then(|| String::from_utf8_lossy(&result.stdout).into_owned())
}

impl Commands {
    pub fn new(session_program: String, waker: LateWaker) -> Self {
        Self {
            session_program,
            waker,
            queue: Arc::new(Mutex::new(Vec::new())),
            runs: Vec::new(),
            report: Box::new(|_| {}),
        }
    }

    /// Says what could not be done to `report` (a worker that could not start), on the plugin thread.
    pub fn reporting(mut self, report: impl Fn(&str) + 'static) -> Self {
        self.report = Box::new(report);
        self
    }

    /// Says `text` to the journal through the reporter, on the plugin thread.
    pub fn say(&self, text: &str) {
        (self.report)(text);
    }

    /// What finished since the last call, in the order it did.
    pub fn take(&self) -> Vec<Done> {
        std::mem::take(&mut *self.queue.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn spawn(&mut self, name: &str, body: impl FnOnce(&Stop) -> Option<Done> + Send + 'static) {
        self.runs.retain(|run| !run.done.load(Ordering::Acquire));
        let queue = Arc::clone(&self.queue);
        let waker = self.waker.clone();
        let done = Arc::new(AtomicBool::new(false));
        let finished = Arc::clone(&done);
        let worker = Worker::spawn(
            name,
            || {},
            move |stop| {
                if let Some(answer) = body(stop) {
                    queue
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(answer);
                    waker.wake();
                }
                finished.store(true, Ordering::Release);
            },
        );
        match worker {
            Ok(worker) => self.runs.push(Run {
                done,
                _worker: worker,
            }),
            Err(error) => (self.report)(&format!("a worker for {name} could not start: {error}")),
        }
    }

    /// Reads the accounts, the sessions and the remembered choice: three programs, three workers, in the order the QML started them.
    pub fn load(&mut self) {
        let program = self.session_program.clone();
        self.spawn("greeter-users", {
            let program = program.clone();
            move |_| {
                let text = output(&program, &["users"]).unwrap_or_default();
                let mut users: Vec<User> = parse(&text, "users", Vec::new());
                for user in &mut users {
                    // The blurred copy is looked for here, where a stat may wait.
                    user.twin = !user.wallpaper.is_empty()
                        && twin_of(Path::new(&user.wallpaper)).is_some_and(|twin| twin.is_file());
                }
                Some(Done::Users(users))
            }
        });
        self.spawn("greeter-sessions", {
            let program = program.clone();
            move |_| {
                let text = output(&program, &["sessions"]).unwrap_or_default();
                Some(Done::Sessions(parse(&text, "sessions", Vec::new())))
            }
        });
        self.spawn("greeter-recall", move |_| {
            let text = output(&program, &["recall"]).unwrap_or_default();
            Some(Done::Recalled {
                user: parse(&text, "user", String::new()),
                session: parse(&text, "session", String::new()),
            })
        });
    }

    /// Asks which biometric methods `user` can use with greetd's PAM service.
    pub fn biometrics(&mut self, user: String) {
        let program = self.session_program.clone();
        self.spawn("greeter-biometrics", move |_| {
            let text = output(&program, &["biometrics", &user, "greetd"]).unwrap_or_default();
            let found: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            Some(Done::Biometrics {
                fingerprint: found["fingerprint"].as_bool() == Some(true),
                face: found["face"].as_bool() == Some(true),
                user,
            })
        });
    }

    /// Writes the choice a login made, so that the next greeter starts on it.
    pub fn remember(&mut self, user: String, session: String) {
        let program = self.session_program.clone();
        self.spawn("greeter-remember", move |_| {
            let _ = output(&program, &["remember", &user, &session]);
            Some(Done::Remembered)
        });
    }

    /// Tells [`Done::Exited`] after `delay`.
    pub fn exit_after(&mut self, delay: Duration) {
        self.spawn("greeter-exit", move |stop| {
            (!stop.sleep(delay)).then_some(Done::Exited)
        });
    }
}
