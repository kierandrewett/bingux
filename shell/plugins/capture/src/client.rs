//! The worker as a program: `bingux-shell-client` started through the compositor, which gives it the session's display and ends it
//! with the session. A job that runs for long (a recording) says where it is in a state file, because the plugin cannot read a
//! program's output before it ends; [`Follower`] reads that file off the plugin thread.

use std::cell::{Cell, RefCell};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use bingux_shell_host::Chores;
use bingux_shell_host::Say;
use gnoblin::process::{Process, Signal, Stream};
use gnoblin::{Host, LogLevel};

use crate::follow::Follower;
use crate::tool::Screen;
use crate::worker::{Event, Found, Frozen, Job, Worker, parse_found, parse_frozen};

/// What the capture tool says when there is no runtime directory to keep its pictures in.
pub const NO_RUNTIME: &str =
    "The capture tool keeps its pictures in the runtime directory, and XDG_RUNTIME_DIR is not set";

/// The worker started through `host`.
pub struct Client {
    host: Host,
    program: String,
    dir: Option<PathBuf>,
    /// What tells this plugin generation's names from an earlier one's: a reload starts counting from one again, and a worker of
    /// the earlier generation may still be running under the names it was given.
    generation: u128,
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
    last: Told,
}

/// The failure last told, so that the same text is not told twice in a row (`lastNotifiedError`); forgotten when a capture starts, as
/// the QML tool did on every opening, so a second failure of the same kind is told again.
#[derive(Default)]
struct Told(RefCell<String>);

impl Told {
    /// Whether `detail` is new, and now told.
    fn is_new(&self, detail: &str) -> bool {
        if *self.0.borrow() == detail {
            return false;
        }
        *self.0.borrow_mut() = detail.to_owned();
        true
    }

    fn forget(&self) {
        self.0.borrow_mut().clear();
    }
}

impl Notifier {
    fn failure(&self, detail: &str) {
        if !self.last.is_new(detail) {
            return;
        }
        let started = self
            .host
            .command(&self.program)
            .args(["notify-failure", detail])
            .stdout(Stream::Discard)
            .stderr(Stream::Inherit)
            .spawn();
        if let Err(error) = started {
            self.host.say(
                LogLevel::Warn,
                &format!("capture: the failure could not be notified: {error}"),
            );
        }
    }
}

impl Client {
    /// A worker that runs `program`, keeping its files in `dir`.
    pub fn new(host: Host, program: String, dir: Option<PathBuf>, chores: Chores) -> Self {
        Self {
            notifier: Rc::new(Notifier {
                host: host.clone(),
                program: program.clone(),
                last: Told::default(),
            }),
            host,
            program,
            dir,
            chores,
            generation: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_nanos()),
            jobs: Cell::new(0),
        }
    }

    /// Where the frozen pictures and the state files are: a folder of the runtime directory, which only the user can open. There is
    /// none without the runtime directory: a picture of the whole desktop does not go to a folder others can read.
    pub fn default_dir() -> Option<PathBuf> {
        std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join("bingux-capture"))
    }

    /// The folder of the pictures and state files, made if it is not there, readable by the user alone; or why there is none.
    fn private_dir(&self) -> Result<&Path, String> {
        let Some(dir) = self.dir.as_deref() else {
            return Err(NO_RUNTIME.to_owned());
        };
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(|error| format!("{}: {error}", dir.display()))?;
        Ok(dir)
    }

    fn next(&self) -> u64 {
        self.jobs.set(self.jobs.get() + 1);
        self.jobs.get()
    }

    fn warn(&self, text: &str) {
        self.host.say(LogLevel::Warn, &format!("capture: {text}"));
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
        let dir = match self.private_dir() {
            Ok(dir) => dir,
            Err(warning) => {
                done(Frozen {
                    warning,
                    ..Frozen::default()
                });
                return;
            }
        };
        let token = format!(
            "p{}-{:x}-{}",
            std::process::id(),
            self.generation,
            self.next()
        );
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
            .arg(dir.to_string_lossy())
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
        let dir = self.private_dir()?;
        let id = self.next();
        // A failure of this capture is news again, even if the last one died of the same cause.
        self.notifier.last.forget();
        let state = dir.join(format!(
            "job-{}-{:x}-{id}.json",
            std::process::id(),
            self.generation
        ));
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

/// How old a frozen picture is before a plugin that starts removes it. A worker reads its pictures when it starts, so one this old has
/// no reader; a picture of a capture that is under way is younger than this, or its worker has long finished reading it.
pub const PICTURE_KEPT: Duration = Duration::from_secs(5 * 60);

/// Removes the frozen pictures left in `dir` that nobody can still be reading: older than [`PICTURE_KEPT`] at `now`, and made by a
/// process that `alive` says is gone. The folder is shared by every session of the user, so a picture of another session's
/// compositor is not this plugin's to remove while that compositor runs, and a name that does not say whose it is stays. It never
/// removes anything else: a worker removes its own state files when it ends (`Events::clean` in the client program), and the plugin
/// that started it removes them too if it is still there, so a recording that outlives a reload keeps its files.
pub fn sweep(dir: &Path, now: SystemTime, alive: &dyn Fn(u32) -> bool) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        // `p{pid}-{generation}-{n}-...`
        let Some(pid) = name
            .strip_prefix('p')
            .and_then(|rest| rest.split('-').next())
            .and_then(|pid| pid.parse::<u32>().ok())
        else {
            continue;
        };
        let old = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .is_ok_and(|modified| {
                now.duration_since(modified)
                    .is_ok_and(|age| age > PICTURE_KEPT)
            });
        if old && !alive(pid) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Whether the process `pid` runs, by the process list the system keeps. Without that list nothing is known, so it does.
pub fn process_alive(pid: u32) -> bool {
    process_alive_in(Path::new("/proc"), pid)
}

fn process_alive_in(proc: &Path, pid: u32) -> bool {
    !proc.is_dir() || proc.join(pid.to_string()).exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_is_told_once_until_the_next_capture_starts_and_then_told_again() {
        let told = Told::default();
        let death = "The capture worker stopped unexpectedly. Check the session log.";
        assert!(told.is_new(death), "the first death is told");
        assert!(
            !told.is_new(death),
            "the same text twice in a row is told once"
        );
        told.forget();
        assert!(
            told.is_new(death),
            "a second capture that dies the same way is told again"
        );
        assert!(told.is_new("another cause"));
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "bingux-capture-sweep-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Sets when a file was last written.
    fn age(path: &Path, by: Duration) {
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(SystemTime::now() - by).unwrap();
    }

    #[test]
    fn a_reload_removes_only_pictures_nobody_can_still_be_reading() {
        let dir = scratch("sweep");
        for name in [
            "job-7-a-1.json",
            "job-7-a-1.tmp",
            "job-7-a-1.stop",
            "p7-a-1-plain.png",
            "p7-a-1-cursor.png",
            "p7-a-2-plain.png",
            "p8-a-1-plain.png",
            "p-unnamed.png",
        ] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        let old = PICTURE_KEPT + Duration::from_secs(60);
        for name in [
            "p7-a-1-plain.png",
            "p7-a-1-cursor.png",
            "p8-a-1-plain.png",
            "p-unnamed.png",
        ] {
            age(&dir.join(name), old);
        }
        // A recording that has run for hours: its state and stop files are as old as the recording.
        for name in ["job-7-a-1.json", "job-7-a-1.tmp", "job-7-a-1.stop"] {
            age(&dir.join(name), Duration::from_secs(6 * 3600));
        }
        // Process 8 is another session's compositor, still running: all sessions of a user share the folder.
        sweep(&dir, SystemTime::now(), &|pid| pid == 8);
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(
            left,
            [
                "job-7-a-1.json",
                "job-7-a-1.stop",
                "job-7-a-1.tmp",
                "p-unnamed.png",
                "p7-a-2-plain.png",
                "p8-a-1-plain.png",
            ],
            "a running recording's files survive a reload, whatever their age; a picture goes only when it is old and its process is gone"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_folder_that_cannot_be_listed_is_left_alone() {
        sweep(
            &std::env::temp_dir().join("bingux-capture-sweep-no-such-folder"),
            SystemTime::now(),
            &|_| false,
        );
    }

    #[test]
    fn a_process_is_taken_to_run_unless_the_process_list_says_it_is_gone() {
        let proc = scratch("proc-list");
        std::fs::create_dir_all(proc.join("41")).unwrap();
        assert!(process_alive_in(&proc, 41));
        assert!(!process_alive_in(&proc, 42));
        // A process list that cannot be read says nothing: every process is taken to run.
        assert!(process_alive_in(&proc.join("absent"), 42));
        assert!(process_alive_in(Path::new("/proc"), std::process::id()));
        let _ = std::fs::remove_dir_all(proc);
    }
}
