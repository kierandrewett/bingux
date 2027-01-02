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
    /// A program could not run or exited badly: what to say to the journal.
    Failed(String),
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

/// What the program printed on its standard output, or why it could not be read: the program did not start, exited badly (with the
/// first line of what it wrote to its standard error), or the output was not text.
fn output(program: &str, args: &[&str]) -> Result<String, String> {
    let name = format!("{program} {}", args.first().copied().unwrap_or_default());
    let result = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("{name} could not start: {error}"))?;
    if !result.status.success() {
        let stderr = String::from_utf8_lossy(&result.stderr);
        let line = stderr.lines().next().unwrap_or_default().trim();
        return Err(format!("{name} {}: {line}", result.status));
    }
    Ok(String::from_utf8_lossy(&result.stdout).into_owned())
}

/// The text of `output`, or nothing and the failure as a [`Done::Failed`] to go with the default.
fn read(program: &str, args: &[&str], done: &mut Vec<Done>) -> String {
    output(program, args).unwrap_or_else(|failure| {
        done.push(Done::Failed(failure));
        String::new()
    })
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

    fn spawn(&mut self, name: &str, body: impl FnOnce(&Stop) -> Vec<Done> + Send + 'static) {
        self.spawn_or(name, Vec::new(), body);
    }

    /// Runs `body` on a worker. When the worker cannot start, `instead` is what the caller would have been told, so that nothing waits
    /// for an answer that cannot come.
    fn spawn_or(
        &mut self,
        name: &str,
        instead: Vec<Done>,
        body: impl FnOnce(&Stop) -> Vec<Done> + Send + 'static,
    ) {
        self.runs.retain(|run| !run.done.load(Ordering::Acquire));
        let queue = Arc::clone(&self.queue);
        let waker = self.waker.clone();
        let done = Arc::new(AtomicBool::new(false));
        let finished = Arc::clone(&done);
        let worker = Worker::spawn(
            name,
            || {},
            move |stop| {
                let answers = body(stop);
                if !answers.is_empty() {
                    queue
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .extend(answers);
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
            Err(error) => {
                (self.report)(&format!("a worker for {name} could not start: {error}"));
                if !instead.is_empty() {
                    self.queue
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .extend(instead);
                    self.waker.wake();
                }
            }
        }
    }

    /// Reads the accounts, the sessions and the remembered choice: three programs, three workers, in the order the QML started them.
    pub fn load(&mut self) {
        let program = self.session_program.clone();
        self.spawn("greeter-users", {
            let program = program.clone();
            move |_| {
                let mut done = Vec::new();
                let text = read(&program, &["users"], &mut done);
                let mut users: Vec<User> = parse(&text, "users", Vec::new());
                for user in &mut users {
                    // The blurred copy is looked for here, where a stat may wait.
                    user.twin = !user.wallpaper.is_empty()
                        && twin_of(Path::new(&user.wallpaper)).is_some_and(|twin| twin.is_file());
                }
                done.push(Done::Users(users));
                done
            }
        });
        self.spawn("greeter-sessions", {
            let program = program.clone();
            move |_| {
                let mut done = Vec::new();
                let text = read(&program, &["sessions"], &mut done);
                done.push(Done::Sessions(parse(&text, "sessions", Vec::new())));
                done
            }
        });
        self.spawn("greeter-recall", move |_| {
            let mut done = Vec::new();
            let text = read(&program, &["recall"], &mut done);
            done.push(Done::Recalled {
                user: parse(&text, "user", String::new()),
                session: parse(&text, "session", String::new()),
            });
            done
        });
    }

    /// Asks which biometric methods `user` can use with greetd's PAM service.
    pub fn biometrics(&mut self, user: String) {
        let program = self.session_program.clone();
        self.spawn("greeter-biometrics", move |_| {
            let mut done = Vec::new();
            let text = read(&program, &["biometrics", &user, "greetd"], &mut done);
            let found: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            done.push(Done::Biometrics {
                fingerprint: found["fingerprint"].as_bool() == Some(true),
                face: found["face"].as_bool() == Some(true),
                user,
            });
            done
        });
    }

    /// Writes the choice a login made, so that the next greeter starts on it.
    pub fn remember(&mut self, user: String, session: String) {
        let program = self.session_program.clone();
        self.spawn_or("greeter-remember", vec![Done::Remembered], move |_| {
            let mut done = Vec::new();
            read(&program, &["remember", &user, &session], &mut done);
            done.push(Done::Remembered);
            done
        });
    }

    /// Tells [`Done::Exited`] after `delay`.
    pub fn exit_after(&mut self, delay: Duration) {
        self.spawn_or("greeter-exit", vec![Done::Exited], move |stop| {
            if stop.sleep(delay) {
                Vec::new()
            } else {
                vec![Done::Exited]
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::thread;
    use std::time::Instant;

    use super::*;

    /// A program in a temporary directory that runs `script`.
    fn program(script: &str) -> (tempfile::TempDir, String) {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("bingux-session");
        std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let name = path.display().to_string();
        (directory, name)
    }

    fn collect(commands: &Commands, count: usize) -> Vec<Done> {
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut found = Vec::new();
        while found.len() < count {
            found.extend(commands.take());
            assert!(Instant::now() < deadline, "only {found:?} came");
            thread::sleep(Duration::from_millis(2));
        }
        found
    }

    #[test]
    fn the_three_reads_answer_with_what_the_program_prints() {
        let (_directory, name) = program(
            r#"case "$1" in
    users) echo '{"users":[{"name":"ada","displayName":"Ada"}]}' ;;
    sessions) echo '{"sessions":[{"id":"gnoblin","name":"Gnoblin","command":["x"],"desktopNames":"Gnoblin"}]}' ;;
    recall) echo '{"user":"ada","session":"gnoblin"}' ;;
esac"#,
        );
        let mut commands = Commands::new(name, LateWaker::new());
        commands.load();
        let found = collect(&commands, 3);
        assert!(
            found
                .iter()
                .any(|done| matches!(done, Done::Users(users) if users.len() == 1))
        );
        assert!(
            found
                .iter()
                .any(|done| matches!(done, Done::Sessions(sessions) if sessions.len() == 1))
        );
        assert!(found.iter().any(|done| matches!(
            done,
            Done::Recalled { user, session } if user == "ada" && session == "gnoblin"
        )));
        assert!(!found.iter().any(|done| matches!(done, Done::Failed(_))));
    }

    #[test]
    fn a_program_that_exits_badly_is_reported_with_its_first_line_of_complaint_and_the_read_is_empty()
     {
        let (_directory, name) = program("echo 'no such account database' >&2; exit 3");
        let mut commands = Commands::new(name, LateWaker::new());
        commands.load();
        let found = collect(&commands, 6);
        let failures: Vec<_> = found
            .iter()
            .filter_map(|done| match done {
                Done::Failed(text) => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(failures.len(), 3, "one report per program run: {found:?}");
        assert!(
            failures
                .iter()
                .all(|text| text.contains("no such account database")),
            "{failures:?}"
        );
        assert!(found.contains(&Done::Sessions(Vec::new())));
    }

    #[test]
    fn a_program_that_is_not_there_is_reported() {
        let mut commands =
            Commands::new("/nonexistent/bingux-session".to_owned(), LateWaker::new());
        commands.remember("ada".to_owned(), "gnoblin".to_owned());
        let found = collect(&commands, 2);
        assert!(
            found
                .iter()
                .any(|done| matches!(done, Done::Failed(text) if text.contains("could not start")))
        );
        assert!(
            found.contains(&Done::Remembered),
            "the login goes on without the choice written"
        );
    }

    #[test]
    fn the_exit_timer_tells_exited_after_its_delay() {
        let mut commands = Commands::new("unused".to_owned(), LateWaker::new());
        commands.exit_after(Duration::from_millis(10));
        assert_eq!(collect(&commands, 1), [Done::Exited]);
    }
}
