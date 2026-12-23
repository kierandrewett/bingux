//! The sound the desktop plays, for every plugin that shows it: one meter for the session.
//!
//! `bingux-audio-meter` is a program that listens to the sound server and prints one JSON array of the playing streams per
//! line, whenever they change. The dock's tiles and the switcher's cards both show which application plays sound, so both need
//! its lists, and a second meter is a second connection to the sound server for nothing. They share one through the plugin
//! exports and events that `design/shell.md` ("Plugins talk to each other ...") names as the only channel between plugins:
//!
//! - **Export [`EXPORT`]** takes no arguments and answers the meter's last list as the meter printed it (a JSON text, `[]` before
//!   the first). Whichever plugin holds it owns the meter.
//! - **Event [`CHANGED`]** takes no arguments. The owner emits it after each change of the list. A reader calls the export again.
//! - **Event [`RELEASED`]** takes no arguments. The owner emits it when it lets go (its plugin was turned off or reloaded), after
//!   it has killed the meter and given up the export, so that a reader takes the meter over.
//!
//! [`Sound::start`] decides which plugin it is: it asks for the export, and a plugin that gets no answer starts the meter itself,
//! exports the list and becomes the owner. Plugins start one after another on the one plugin thread, so the second to start always
//! finds the first's export: there is never a moment with two meters, whichever order the plugins load in and whichever of them is
//! turned off. A reader that hears [`RELEASED`] asks again and, finding no owner, becomes it. Nothing polls: a reader sleeps until
//! an event, and the meter's thread sleeps in the kernel on its pipe.
//!
//! The meter stays a child program, read on a [`Worker`] (`design/surfaces/dock.md`, "The audio meter"). It is started again three
//! seconds after it ends, and the list is empty meanwhile.

use std::cell::RefCell;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gnoblin::{Host, LogLevel, Poster, Subscription, Val};
use serde_json::Value;

use crate::worker::{Stop, Worker};

/// The export that answers the meter's last list.
pub const EXPORT: &str = "bingux.audio.streams";
/// The event the owner emits after each change of the list.
pub const CHANGED: &str = "bingux.audio.changed";
/// The event the owner emits when it lets go of the meter.
pub const RELEASED: &str = "bingux.audio.released";

/// How long the meter is left alone after it ends before it is started again (`DockActivity.qml:28`).
const RESTART: Duration = Duration::from_secs(3);

/// What a list says before the meter has printed one.
const NOTHING: &str = "[]";

/// What a playing stream says of the program that plays it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stream {
    /// `application.id`, else `application.desktop`.
    pub desktop_id: String,
    /// `application.process.binary`.
    pub binary: String,
    /// `application.name`, else `node.name`.
    pub name: String,
}

impl Stream {
    fn of(node: &Value) -> Self {
        let properties = &node["properties"];
        let text = |key: &str| {
            properties[key]
                .as_str()
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        };
        Self {
            desktop_id: text("application.id")
                .or_else(|| text("application.desktop"))
                .unwrap_or_default(),
            binary: text("application.process.binary").unwrap_or_default(),
            name: text("application.name")
                .or_else(|| text("node.name"))
                .unwrap_or_default(),
        }
    }
}

/// The streams one list lists, or `None` for text that is not a list.
pub fn parse_streams(line: &str) -> Option<Vec<Stream>> {
    let value: Value = serde_json::from_str(line).ok()?;
    Some(value.as_array()?.iter().map(Stream::of).collect())
}

/// The meter's program: what `env` says `BINGUX_AUDIO_METER` is, else `bingux-audio-meter` on the path.
pub fn meter_command(env: &dyn Fn(&str) -> Option<String>) -> String {
    env("BINGUX_AUDIO_METER")
        .filter(|program| !program.is_empty())
        .unwrap_or_else(|| "bingux-audio-meter".to_owned())
}

thread_local! {
    /// The owner's last list, which its export answers. Each plugin library has its own, as it has its own thread-locals.
    static LATEST: RefCell<String> = RefCell::new(NOTHING.to_owned());
}

/// What a plugin keeps to show sound: dropped when its generation retires, which lets go of the meter if this plugin owns it.
pub struct Sound {
    /// Held for its `Drop`, which lets go of the meter.
    _inner: Rc<Inner>,
}

struct Inner {
    host: Host,
    /// Where each list goes: the plugin's own. Called on the plugin thread.
    update: fn(Vec<Stream>),
    role: RefCell<Role>,
    /// The two event subscriptions, ended with the sound.
    listening: RefCell<Vec<Subscription>>,
}

enum Role {
    /// Not decided yet, or the meter could not be started: nothing is shown and nothing is owned.
    Idle,
    /// Another plugin owns the meter and tells this one the lists.
    Reader,
    /// This plugin runs the meter and answers the export.
    Owner(Owned),
}

/// What the owner holds: the thread that reads the meter, and the export.
struct Owned {
    worker: Worker,
    export: Option<Subscription>,
}

impl Sound {
    /// Starts showing sound: each list of playing streams goes to `update` on the plugin thread. Reads the meter's lists from the
    /// plugin that owns the meter, else starts the meter and owns it.
    pub fn start(host: &Host, update: fn(Vec<Stream>)) -> Self {
        let inner = Rc::new(Inner {
            host: host.clone(),
            update,
            role: RefCell::new(Role::Idle),
            listening: RefCell::new(Vec::new()),
        });
        // Listen first, ask second: events are not replayed, so a plugin that asked before it listened could miss the one the owner
        // emits in between.
        for (event, act) in [
            (CHANGED, Inner::heard as fn(&Rc<Inner>)),
            (RELEASED, Inner::released),
        ] {
            let weak: Weak<Inner> = Rc::downgrade(&inner);
            match host.on_event(event, move |_| {
                if let Some(inner) = weak.upgrade() {
                    act(&inner);
                }
                Ok(())
            }) {
                Ok(subscription) => inner.listening.borrow_mut().push(subscription),
                Err(error) => host.log_at(
                    LogLevel::Warn,
                    &format!("sound: the event {event} cannot be heard: {error}"),
                ),
            }
        }
        inner.claim();
        Self { _inner: inner }
    }
}

impl Inner {
    /// Asks for the owner's list: a plugin that is answered reads from it, and one that is not owns the meter.
    fn claim(self: &Rc<Self>) {
        match self.host.call_export(EXPORT, &[]) {
            Ok(text) => {
                *self.role.borrow_mut() = Role::Reader;
                self.deliver(&text);
            }
            Err(error) => self.own(&error.to_string()),
        }
    }

    /// The owner's list changed.
    fn heard(self: &Rc<Self>) {
        if !matches!(*self.role.borrow(), Role::Reader) {
            return;
        }
        if let Ok(text) = self.host.call_export(EXPORT, &[]) {
            self.deliver(&text);
        }
    }

    /// The owner let go: a reader asks again, and takes the meter over when nobody answers.
    fn released(self: &Rc<Self>) {
        if matches!(*self.role.borrow(), Role::Reader) {
            self.claim();
        }
    }

    fn deliver(&self, text: &str) {
        if let Some(streams) = parse_streams(text) {
            (self.update)(streams);
        }
    }

    /// Starts the meter and exports its lists. `why` is what the ask for the export answered.
    fn own(self: &Rc<Self>, why: &str) {
        LATEST.with(|latest| NOTHING.clone_into(&mut latest.borrow_mut()));
        let worker = match start_meter(self.host.poster(), self.update) {
            Ok(worker) => worker,
            Err(error) => {
                self.host.log_at(
                    LogLevel::Warn,
                    &format!("sound: the audio meter cannot start: {error}"),
                );
                return;
            }
        };
        let export = match self.host.export(EXPORT, |_| {
            Ok(Val::Text(LATEST.with(|latest| latest.borrow().clone())))
        }) {
            Ok(subscription) => Some(subscription),
            Err(error) => {
                // A core without exports cannot share the meter: this plugin shows its own and nothing else can ask.
                self.host.log_at(
                    LogLevel::Info,
                    &format!("sound: the meter is not shared ({why}; {error})"),
                );
                None
            }
        };
        *self.role.borrow_mut() = Role::Owner(Owned { worker, export });
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        for subscription in self.listening.take() {
            let _ = subscription.unsubscribe();
        }
        let role = std::mem::replace(&mut *self.role.borrow_mut(), Role::Idle);
        if let Role::Owner(Owned { worker, export }) = role {
            // The meter ends first, then the export goes, then the readers are told: one that takes over finds no owner and no meter.
            drop(worker);
            if let Some(export) = export {
                let _ = export.unsubscribe();
            }
            let _ = self.host.emit_event(RELEASED, &[]);
        }
    }
}

/// One run of the meter: each list it prints goes to `list` until it ends or `stop` is set. `child` holds the running child so
/// that the worker's wake-up can kill it, which ends the blocking read.
fn run_meter(
    program: &str,
    list: &dyn Fn(String),
    child: &Mutex<Option<Child>>,
    stop: &Stop,
) -> std::io::Result<()> {
    let mut started = Command::new(program)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .stdin(Stdio::null())
        .spawn()?;
    let output = started.stdout.take();
    {
        let mut slot = child.lock().unwrap_or_else(PoisonError::into_inner);
        if stop.is_set() {
            let _ = started.kill();
        }
        *slot = Some(started);
    }
    if let Some(output) = output {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            if parse_streams(&line).is_some() {
                list(line);
            }
        }
    }
    let ended = child.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some(mut ended) = ended {
        let _ = ended.wait();
    }
    Ok(())
}

/// A list reached the plugin thread: it is what the export answers from now on, and every plugin is told.
fn publish(host: &Host, text: String, update: fn(Vec<Stream>)) {
    let changed = LATEST.with(|latest| {
        let mut latest = latest.borrow_mut();
        if *latest == text {
            return false;
        }
        latest.clone_from(&text);
        true
    });
    if !changed {
        return;
    }
    if let Some(streams) = parse_streams(&text) {
        update(streams);
    }
    let _ = host.emit_event(CHANGED, &[]);
}

/// Starts the thread that keeps the meter running. Dropping the [`Worker`] kills the meter and joins the thread.
fn start_meter(poster: Poster, update: fn(Vec<Stream>)) -> std::io::Result<Worker> {
    let child: Arc<Mutex<Option<Child>>> = Arc::default();
    let killer = Arc::clone(&child);
    Worker::spawn(
        "bingux-audio",
        move || {
            if let Some(running) = killer
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_mut()
            {
                let _ = running.kill();
            }
        },
        move |stop| {
            let program = meter_command(&|name| std::env::var(name).ok());
            let mut reported = false;
            while !stop.is_set() {
                let result = run_meter(
                    &program,
                    &move |text| {
                        let _ = poster.post(move |host| publish(host, text, update));
                    },
                    &child,
                    stop,
                );
                if let Err(error) = result
                    && !std::mem::replace(&mut reported, true)
                {
                    poster.log_at(
                        LogLevel::Warn,
                        &format!(
                            "sound: {program} did not start, so no application shows sound: {error}"
                        ),
                    );
                }
                if stop.is_set() {
                    break;
                }
                let _ = poster.post(move |host| publish(host, NOTHING.to_owned(), update));
                if stop.sleep(RESTART) {
                    break;
                }
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_meter_line_gives_the_streams_by_the_names_matching_uses() {
        let line = r#"[{"id":7,"properties":{"application.id":"","application.desktop":"player.desktop","application.process.binary":"/usr/bin/player","application.name":"","node.name":"output.player"}}]"#;
        assert_eq!(
            parse_streams(line),
            Some(vec![Stream {
                desktop_id: "player.desktop".into(),
                binary: "/usr/bin/player".into(),
                name: "output.player".into()
            }])
        );
        assert_eq!(parse_streams("[]"), Some(Vec::new()));
        assert_eq!(parse_streams("{}"), None);
        assert_eq!(parse_streams("not json"), None);
    }

    #[test]
    fn the_meter_is_the_one_the_environment_names_else_the_default() {
        assert_eq!(meter_command(&|_| None), "bingux-audio-meter");
        assert_eq!(
            meter_command(&|name| (name == "BINGUX_AUDIO_METER").then(|| "/x/meter".to_owned())),
            "/x/meter"
        );
        assert_eq!(
            meter_command(&|_| Some(String::new())),
            "bingux-audio-meter"
        );
    }
}
