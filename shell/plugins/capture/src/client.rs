//! The worker as a program: `bingux-shell-client` started through the compositor, which gives it the session's display and ends it
//! with the session. A job that runs for long (a recording) says where it is in a state file, because the plugin cannot read a
//! program's output before it ends; [`Follower`] reads that file off the plugin thread.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use bingux_shell_host::Chores;
use gnoblin::process::{Process, Signal, Stream};
use gnoblin::{Host, LogLevel};

use crate::follow::Follower;
use crate::tool::Screen;
use crate::worker::{Event, Found, Frozen, Job, Worker, parse_found, parse_frozen};

/// The worker started through `host`.
pub struct Client {
    host: Host,
    program: String,
    dir: PathBuf,
    jobs: Cell<u64>,
    notifier: Rc<Notifier>,
    /// Removes what a job leaves, off the plugin thread.
    chores: Chores,
}

/// Tells the user that a capture failed, as the QML tool did (`notifyError`: `ShellNotifications.send("Capture failed", detail)`).
/// It is the worker program that sends it, since a plugin has no way to the notification server of its own; so it can only tell
/// of a failure of a worker that started. The same text is told once.
struct Notifier {
    host: Host,
    program: String,
    last: RefCell<String>,
}

impl Notifier {
    fn failure(&self, detail: &str) {
        if *self.last.borrow() == detail {
            return;
        }
        *self.last.borrow_mut() = detail.to_owned();
        let started = self
            .host
            .command(&self.program)
            .args(["notify-failure", detail])
            .stdout(Stream::Discard)
            .stderr(Stream::Inherit)
            .spawn();
        if let Err(error) = started {
            self.host.log_at(
                LogLevel::Warn,
                &format!("capture: the failure could not be notified: {error}"),
            );
        }
    }
}

impl Client {
    /// A worker that runs `program`, keeping its files in `dir`.
    pub fn new(host: Host, program: String, dir: PathBuf, chores: Chores) -> Self {
        Self {
            notifier: Rc::new(Notifier {
                host: host.clone(),
                program: program.clone(),
                last: RefCell::default(),
            }),
            host,
            program,
            dir,
            chores,
            jobs: Cell::new(0),
        }
    }

    /// Where the frozen pictures and the state files are: a folder of the runtime directory, which only the user can open.
    pub fn default_dir() -> PathBuf {
        std::env::var_os("XDG_RUNTIME_DIR")
            .map_or_else(std::env::temp_dir, PathBuf::from)
            .join("bingux-capture")
    }

    fn next(&self) -> u64 {
        self.jobs.set(self.jobs.get() + 1);
        self.jobs.get()
    }

    fn warn(&self, text: &str) {
        self.host
            .log_at(LogLevel::Warn, &format!("capture: {text}"));
    }

    /// What a worker that did not start is told to the user as, and logged.
    fn not_started(&self, error: &dyn std::fmt::Display) -> String {
        let reason = format!("The capture worker could not be started: {error}");
        self.warn(&reason);
        reason
    }
}

/// The answer to one question for the worker: given once, by the program's end or by the failure to start it, whichever comes.
struct Answer<T>(Rc<RefCell<Option<T>>>);

impl<T> Clone for Answer<T> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<T> Answer<T> {
    fn new(done: T) -> Self {
        Self(Rc::new(RefCell::new(Some(done))))
    }

    /// Hands the callback to `with`, once.
    fn give(&self, with: impl FnOnce(T)) {
        let done = self.0.borrow_mut().take();
        if let Some(done) = done {
            with(done);
        }
    }
}

struct Running {
    process: Process,
    state: PathBuf,
}

impl Job for Running {
    fn stop(&self, hovered_at: Option<f64>) {
        if let Some(at) = hovered_at {
            let _ = std::fs::write(self.state.with_extension("stop"), format!("{at:.0}"));
        }
        let _ = self.process.signal(Signal::Term);
    }
}

impl Worker for Client {
    fn capabilities(&self, done: Box<dyn FnOnce(Found)>) {
        let done = Answer::new(done);
        let waiting = done.clone();
        let started = self
            .host
            .command(&self.program)
            .arg("capabilities")
            .stdout(Stream::Capture)
            .stderr(Stream::Discard)
            .timeout(15_000)
            .on_exit(move |_, exit| waiting.give(|done| done(parse_found(&exit.stdout))))
            .spawn();
        if let Err(error) = started {
            let reason = self.not_started(&error);
            done.give(|done| {
                done(Found {
                    reason,
                    ..Found::default()
                });
            });
        }
    }

    fn preview(&self, screens: &[Screen], done: Box<dyn FnOnce(Frozen)>) {
        let token = format!("p{}-{}", std::process::id(), self.next());
        let body = serde_json::json!({
            "screens": screens.iter().map(|screen| serde_json::json!({
                "name": screen.name, "x": screen.x, "y": screen.y, "width": screen.width, "height": screen.height,
            })).collect::<Vec<_>>(),
        })
        .to_string();
        let done = Answer::new(done);
        let waiting = done.clone();
        let started = self
            .host
            .command(&self.program)
            .args(["preview", "--dir"])
            .arg(self.dir.to_string_lossy())
            .args(["--token", &token])
            .stdin(body)
            .stdout(Stream::Capture)
            .stderr(Stream::Discard)
            .timeout(20_000)
            .on_exit(move |_, exit| waiting.give(|done| done(parse_frozen(&exit.stdout))))
            .spawn();
        if let Err(error) = started {
            let warning = self.not_started(&error);
            done.give(|done| {
                done(Frozen {
                    warning,
                    ..Frozen::default()
                });
            });
        }
    }

    fn start(&self, request: &str, heard: Box<dyn Fn(Event)>) -> Result<Box<dyn Job>, String> {
        std::fs::create_dir_all(&self.dir)
            .map_err(|error| format!("{}: {error}", self.dir.display()))?;
        let id = self.next();
        let state = self
            .dir
            .join(format!("job-{}-{id}.json", std::process::id()));
        let _ = std::fs::remove_file(&state);
        let heard: Rc<dyn Fn(Event)> = Rc::from(heard);
        let last: Rc<RefCell<String>> = Rc::default();
        let ended = Rc::new(Cell::new(false));
        let follower: Rc<RefCell<Option<Follower>>> = Rc::default();
        // What the state file says, when it says something new.
        let read = {
            let (heard, last, ended) = (Rc::clone(&heard), Rc::clone(&last), Rc::clone(&ended));
            Rc::new(move |text: &str| {
                let text = text.trim();
                if text.is_empty() || ended.get() || *last.borrow() == text {
                    return;
                }
                *last.borrow_mut() = text.to_owned();
                if let Some(event) = Event::parse(text) {
                    if event.is_last() {
                        ended.set(true);
                    }
                    heard(event);
                }
            })
        };
        let exit_read = Rc::clone(&read);
        let exit_heard = Rc::clone(&heard);
        let exit_ended = Rc::clone(&ended);
        let exit_follower = Rc::clone(&follower);
        let exit_state = state.clone();
        let exit_notifier = Rc::clone(&self.notifier);
        let exit_chores = self.chores.clone();
        let portal = serde_json::from_str::<serde_json::Value>(request)
            .is_ok_and(|request| request["portal"].as_bool() == Some(true));
        let spawned = self
            .host
            .command(&self.program)
            .arg("capture")
            .arg("--state")
            .arg(state.to_string_lossy())
            .stdin(request.to_owned())
            .stdout(Stream::Capture)
            .stderr(Stream::Inherit)
            .on_exit(move |_, exit| {
                // Nothing follows a job that is over.
                exit_follower.borrow_mut().take();
                // The last event is the last line of the output; the state file may not have been read since it was written.
                if let Some(line) = exit
                    .stdout
                    .lines()
                    .rev()
                    .find(|line| Event::parse(line).is_some_and(|event| event.is_last()))
                {
                    exit_read(line);
                }
                if !exit_ended.get() {
                    exit_ended.set(true);
                    let message = "The capture worker stopped unexpectedly. Check the session log.";
                    // A request of the portal backend reports a failure through its result (`onExited`: `activeRequest === ""`).
                    if !portal {
                        exit_notifier.failure(message);
                    }
                    exit_heard(Event::Error {
                        message: message.to_owned(),
                        partial: String::new(),
                    });
                }
                let gone = exit_state.clone();
                exit_chores.run(move || {
                    let _ = std::fs::remove_file(gone.with_extension("stop"));
                    let _ = std::fs::remove_file(&gone);
                    Ok(())
                });
            })
            .spawn()
            .map_err(|error| format!("The capture worker could not be started: {error}"))?;
        match Follower::start(&self.host, id, state.clone(), read) {
            Ok(started) => *follower.borrow_mut() = Some(started),
            Err(error) => self.warn(&format!("a running capture cannot be followed: {error}")),
        }
        Ok(Box::new(Running {
            process: spawned,
            state,
        }))
    }

    fn choose_folder(&self, done: Box<dyn FnOnce(Result<Option<String>, String>)>) {
        let done = Answer::new(done);
        let waiting = done.clone();
        let started = self
            .host
            .command(&self.program)
            .arg("choose-folder")
            .stdout(Stream::Capture)
            .stderr(Stream::Discard)
            .on_exit(move |_, exit| {
                waiting.give(|done| {
                    let value: serde_json::Value = exit
                        .stdout
                        .lines()
                        .rev()
                        .find_map(|line| serde_json::from_str(line).ok())
                        .unwrap_or_default();
                    if let Some(path) = value["path"].as_str() {
                        done(Ok(Some(path.to_owned())));
                    } else if let Some(error) = value["error"].as_str() {
                        done(Err(error.to_owned()));
                    } else {
                        done(Ok(None));
                    }
                });
            })
            .spawn();
        if let Err(error) = started {
            let reason = self.not_started(&error);
            done.give(|done| done(Err(reason)));
        }
    }
}
