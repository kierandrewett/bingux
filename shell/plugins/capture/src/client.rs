//! The worker as a program: `bingux-shell-client` started through the compositor, which gives it the session's display and ends it
//! with the session. A job that runs for long (a recording) says where it is in a state file, because the plugin cannot read a
//! program's output before it ends.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use gnoblin::process::{Process, Signal, Stream};
use gnoblin::{Host, LogLevel, Subscription};

use crate::tool::Screen;
use crate::worker::{Event, Found, Frozen, Job, Worker, parse_found, parse_frozen};

/// How often the state file of a running job is read.
const POLL_MS: u32 = 200;

/// The worker started through `host`.
pub struct Client {
    host: Host,
    program: String,
    dir: PathBuf,
    jobs: Cell<u64>,
}

impl Client {
    /// A worker that runs `program`, keeping its files in `dir`.
    pub fn new(host: Host, program: String, dir: PathBuf) -> Self {
        Self {
            host,
            program,
            dir,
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
        let mut done = Some(done);
        let started = self
            .host
            .command(&self.program)
            .arg("capabilities")
            .stdout(Stream::Capture)
            .stderr(Stream::Discard)
            .timeout(15_000)
            .on_exit(move |_, exit| {
                if let Some(done) = done.take() {
                    done(parse_found(&exit.stdout));
                }
            })
            .spawn();
        if let Err(error) = started {
            self.warn(&format!("the worker could not be started: {error}"));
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
        let mut done = Some(done);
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
            .on_exit(move |_, exit| {
                if let Some(done) = done.take() {
                    done(parse_frozen(&exit.stdout));
                }
            })
            .spawn();
        if let Err(error) = started {
            self.warn(&format!("the worker could not be started: {error}"));
        }
    }

    fn start(&self, request: &str, heard: Box<dyn Fn(Event)>) -> Result<Box<dyn Job>, String> {
        std::fs::create_dir_all(&self.dir)
            .map_err(|error| format!("{}: {error}", self.dir.display()))?;
        let state = self
            .dir
            .join(format!("job-{}-{}.json", std::process::id(), self.next()));
        let _ = std::fs::remove_file(&state);
        let heard: Rc<dyn Fn(Event)> = Rc::from(heard);
        let last: Rc<RefCell<String>> = Rc::default();
        let ended = Rc::new(Cell::new(false));
        let timer: Rc<RefCell<Option<Subscription>>> = Rc::default();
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
        let exit_timer = Rc::clone(&timer);
        let exit_state = state.clone();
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
                if let Some(subscription) = exit_timer.borrow_mut().take() {
                    let _ = subscription.unsubscribe();
                }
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
                    exit_heard(Event::Error {
                        message: "The capture worker stopped unexpectedly. Check the session log."
                            .to_owned(),
                        partial: String::new(),
                    });
                }
                let _ = std::fs::remove_file(&exit_state);
                let _ = std::fs::remove_file(exit_state.with_extension("stop"));
            })
            .spawn()
            .map_err(|error| format!("The capture worker could not be started: {error}"))?;
        let poll_state = state.clone();
        let poll_read = Rc::clone(&read);
        match self.host.every(POLL_MS, move |_| {
            if let Ok(text) = std::fs::read_to_string(&poll_state) {
                poll_read(&text);
            }
        }) {
            Ok(subscription) => *timer.borrow_mut() = Some(subscription),
            Err(error) => self.warn(&format!("a running capture cannot be followed: {error}")),
        }
        Ok(Box::new(Running {
            process: spawned,
            state,
        }))
    }

    fn choose_folder(&self, done: Box<dyn FnOnce(Result<Option<String>, String>)>) {
        let mut done = Some(done);
        let started = self
            .host
            .command(&self.program)
            .arg("choose-folder")
            .stdout(Stream::Capture)
            .stderr(Stream::Discard)
            .on_exit(move |_, exit| {
                let Some(done) = done.take() else {
                    return;
                };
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
            })
            .spawn();
        if let Err(error) = started {
            self.warn(&format!("the worker could not be started: {error}"));
        }
    }
}
