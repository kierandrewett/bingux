//! What the badges on a card say: whether the window's application plays sound, and how many notifications it has.
//!
//! Both are the QML's (`AppIcon.qml:29-34`, `MediaMatch.js`). The sound comes from `bingux-audio-meter`, a program that prints one
//! JSON array of the playing streams per line whenever they change (`DockActivity.qml`); it is started again three seconds
//! after it ends. The notifications are those of the notification history the notifications plugin keeps in
//! `$XDG_STATE_HOME/bingux/notifications/history.json` (the QML's `NotificationState.allEntries`), read again when the file
//! changes.
//!
//! An application is known by a set of names: its window's application id, its entry's id and its entry's startup class, lower
//! case and without `.desktop`. A stream names its application by `application.id`, else by the program that plays it, else by
//! its name; a notification names it by desktop entry, or, from an older sender with none, by exactly its name.

use std::cell::RefCell;
use std::collections::HashSet;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use bingux_shell_host::{Stop, Worker};
use serde_json::Value;

use crate::apps::AppInfo;

/// How long the meter is left alone after it ends before it is started again (`DockActivity.qml:28`).
const RESTART: Duration = Duration::from_secs(3);

/// `value` as the QML compares it: without `.desktop`, in lower case.
fn normalise(value: &str) -> String {
    value
        .strip_suffix(".desktop")
        .or_else(|| value.strip_suffix(".DESKTOP"))
        .unwrap_or(value)
        .to_lowercase()
}

/// The names an application answers to: its window's application id and, when its entry is known, the entry's id and startup class.
pub fn identities(app_id: &str, info: Option<&AppInfo>) -> HashSet<String> {
    let entry = info.map(|info| (info.id.as_str(), info.startup_class.as_str()));
    [app_id]
        .into_iter()
        .chain(entry.map(|(id, _)| id))
        .chain(entry.map(|(_, class)| class))
        .map(normalise)
        .filter(|name| !name.is_empty())
        .collect()
}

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

    /// Whether the application known by `names` (and, apart from its case, by `entry_name`) plays this stream (`matchesAudio`).
    fn is_of(&self, names: &HashSet<String>, entry_name: &str) -> bool {
        if !self.desktop_id.is_empty() {
            return names.contains(&normalise(&self.desktop_id));
        }
        if !self.binary.is_empty() {
            let binary = self.binary.rsplit('/').next().unwrap_or_default();
            return names.contains(&normalise(binary));
        }
        if self.name.is_empty() {
            return false;
        }
        names.contains(&normalise(&self.name))
            || (!entry_name.is_empty() && normalise(entry_name) == normalise(&self.name))
    }
}

/// The streams one line of the meter's output lists, or `None` for a line that is not a list.
pub fn parse_streams(line: &str) -> Option<Vec<Stream>> {
    let value: Value = serde_json::from_str(line).ok()?;
    Some(value.as_array()?.iter().map(Stream::of).collect())
}

/// A notification of the history, as far as matching goes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Notice {
    pub desktop_entry: String,
    pub app_name: String,
}

impl Notice {
    /// Whether the application known by `names` and `entry_name` sent it (`notificationsForGroup`): by desktop entry when it has
    /// one, else by exactly the application's name.
    fn is_of(&self, names: &HashSet<String>, entry_name: &str) -> bool {
        if !self.desktop_entry.is_empty() {
            return names.contains(&normalise(&self.desktop_entry));
        }
        if self.app_name.is_empty() {
            return false;
        }
        let name = normalise(&self.app_name);
        names.contains(&name) || (!entry_name.is_empty() && normalise(entry_name) == name)
    }
}

/// The notifications of a `history.json` (`{"version": 1, "entries": [{"desktopEntry", "appName", ..}]}`); none for text that is
/// not one.
pub fn parse_history(text: &str) -> Vec<Notice> {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let field = |entry: &Value, key: &str| entry[key].as_str().unwrap_or_default().to_owned();
    value["entries"]
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .map(|entry| Notice {
                    desktop_entry: field(entry, "desktopEntry"),
                    app_name: field(entry, "appName"),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Where the notifications plugin keeps its history.
pub fn history_path() -> Option<PathBuf> {
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state"))
        })?;
    Some(state.join("bingux/notifications/history.json"))
}

/// The history file, read again when its size or its time changes.
struct History {
    path: Option<PathBuf>,
    seen: Option<(SystemTime, u64)>,
    notices: Vec<Notice>,
}

impl History {
    fn refresh(&mut self) {
        let Some(path) = self.path.as_deref() else {
            return;
        };
        let stamp = std::fs::metadata(path)
            .ok()
            .and_then(|meta| Some((meta.modified().ok()?, meta.len())));
        if stamp == self.seen {
            return;
        }
        self.seen = stamp;
        self.notices = stamp
            .and_then(|_| std::fs::read_to_string(path).ok())
            .map(|text| parse_history(&text))
            .unwrap_or_default();
    }
}

/// What the badges are drawn from.
pub struct Badges {
    streams: RefCell<Vec<Stream>>,
    history: RefCell<History>,
}

impl Badges {
    /// Badges that read the notification history at `history` (none: no notification badges).
    pub fn new(history: Option<PathBuf>) -> Self {
        Self {
            streams: RefCell::new(Vec::new()),
            history: RefCell::new(History {
                path: history,
                seen: None,
                notices: Vec::new(),
            }),
        }
    }

    /// The playing streams are now `streams`. True when that is a change.
    pub fn set_streams(&self, streams: Vec<Stream>) -> bool {
        self.streams.replace(streams.clone()) != streams
    }

    /// Whether the application plays sound.
    pub fn playing(&self, names: &HashSet<String>, entry_name: &str) -> bool {
        self.streams
            .borrow()
            .iter()
            .any(|stream| stream.is_of(names, entry_name))
    }

    /// How many notifications the application has.
    pub fn notifications(&self, names: &HashSet<String>, entry_name: &str) -> u32 {
        let mut history = self.history.borrow_mut();
        history.refresh();
        let count = history
            .notices
            .iter()
            .filter(|notice| notice.is_of(names, entry_name))
            .count();
        u32::try_from(count).unwrap_or(u32::MAX)
    }
}

/// The meter's program: `BINGUX_AUDIO_METER`, else `bingux-audio-meter` on the path.
fn meter_program() -> String {
    std::env::var("BINGUX_AUDIO_METER")
        .ok()
        .filter(|program| !program.is_empty())
        .unwrap_or_else(|| "bingux-audio-meter".to_owned())
}

/// One run of the meter: its lists go to `update` until it ends or `stop` is set (the child is killed then, which ends the read).
/// `child` holds the running child so that [`start_meter`]'s wake-up can kill it.
fn run_meter(
    program: &str,
    update: &dyn Fn(Vec<Stream>),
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
            if let Some(streams) = parse_streams(&line) {
                update(streams);
            }
        }
    }
    let ended = child.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some(mut ended) = ended {
        let _ = ended.wait();
    }
    Ok(())
}

/// Starts the thread that keeps the meter running, and answers the [`Worker`] that owns it: dropping it kills the meter and joins
/// the thread. `post` runs a closure on the plugin's thread, where `update` is called with each list; an empty list follows the
/// end of the meter.
pub fn start_meter(
    post: impl Fn(Box<dyn FnOnce() + Send>) + Send + Sync + 'static,
    update: fn(Vec<Stream>),
) -> Option<Worker> {
    let post = Arc::new(post);
    let child: Arc<Mutex<Option<Child>>> = Arc::default();
    let killer = Arc::clone(&child);
    let spawned = Worker::spawn(
        "switcher-audio",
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
            let program = meter_program();
            let mut reported = false;
            while !stop.is_set() {
                let post_each = Arc::clone(&post);
                let result = run_meter(
                    &program,
                    &move |streams| {
                        post_each(Box::new(move || update(streams)));
                    },
                    &child,
                    stop,
                );
                if let Err(error) = result
                    && !std::mem::replace(&mut reported, true)
                {
                    eprintln!("switcher: {program} did not start, so no card shows sound: {error}");
                }
                if stop.is_set() {
                    break;
                }
                post(Box::new(move || update(Vec::new())));
                if stop.sleep(RESTART) {
                    break;
                }
            }
        },
    );
    match spawned {
        Ok(worker) => Some(worker),
        Err(error) => {
            eprintln!("switcher: the audio meter could not start: {error}");
            None
        }
    }
}

/// Reads `StartupWMClass` from the `[Desktop Entry]` group of the entry at `path`; empty when it has none.
pub fn startup_class(path: &Path) -> String {
    let Ok(text) = std::fs::read_to_string(path) else {
        return String::new();
    };
    let mut in_entry = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
        } else if in_entry && let Some(value) = line.strip_prefix("StartupWMClass=") {
            return value.trim().to_owned();
        }
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> HashSet<String> {
        list.iter().map(|name| normalise(name)).collect()
    }

    #[test]
    fn an_application_answers_to_its_window_its_entry_and_its_startup_class() {
        let info = AppInfo {
            id: "org.example.Mail.desktop".to_owned(),
            name: "Mail".to_owned(),
            icon: String::new(),
            startup_class: "MailWindow".to_owned(),
        };
        assert_eq!(
            identities("Mail-App", Some(&info)),
            names(&["mail-app", "org.example.mail", "mailwindow"])
        );
        assert_eq!(identities("x", None), names(&["x"]));
        assert!(identities("", None).is_empty());
    }

    #[test]
    fn a_stream_is_matched_by_its_id_then_its_program_then_its_name() {
        let own = names(&["firefox", "org.mozilla.firefox"]);
        let streams = parse_streams(
            r#"[{"id":1,"properties":{"application.id":"org.mozilla.firefox.desktop","application.name":"x"}},
                {"id":2,"properties":{"application.process.binary":"/usr/lib/firefox/firefox","application.name":"x"}},
                {"id":3,"properties":{"application.name":"Firefox"}},
                {"id":4,"properties":{"application.id":"other","application.name":"Firefox"}},
                {"id":5,"properties":{"node.name":"unrelated"}},
                {"id":6,"properties":{}}]"#,
        )
        .expect("a list");
        let plays: Vec<bool> = streams
            .iter()
            .map(|stream| stream.is_of(&own, ""))
            .collect();
        assert_eq!(plays, [true, true, true, false, false, false]);
        assert!(
            streams[4].is_of(&names(&["a"]), "Unrelated"),
            "the entry's name matches a stream's name"
        );
    }

    #[test]
    fn a_line_that_is_not_a_list_is_no_list() {
        assert_eq!(parse_streams("[]"), Some(Vec::new()));
        assert_eq!(parse_streams("{}"), None);
        assert_eq!(parse_streams("not json"), None);
    }

    #[test]
    fn a_notification_is_matched_by_entry_or_by_an_exact_name_when_it_has_no_entry() {
        let own = names(&["org.example.mail"]);
        let notices = parse_history(
            r#"{"version":1,"entries":[
                {"desktopEntry":"org.example.Mail.desktop","appName":"x"},
                {"desktopEntry":"","appName":"Mail"},
                {"appName":"Mailbox"},
                {"desktopEntry":"other","appName":"Mail"},
                {"desktopEntry":"","appName":""}]}"#,
        );
        assert_eq!(notices.len(), 5);
        let count = notices
            .iter()
            .filter(|notice| notice.is_of(&own, "Mail"))
            .count();
        assert_eq!(count, 2, "the one with the entry and the one named exactly");
    }

    #[test]
    fn a_history_that_is_not_one_has_no_notifications() {
        assert!(parse_history("").is_empty());
        assert!(parse_history("{}").is_empty());
        assert!(parse_history("[1]").is_empty());
    }

    #[test]
    fn the_history_is_read_again_only_when_the_file_changes() {
        let dir =
            std::env::temp_dir().join(format!("bingux-switcher-badges-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("history.json");
        let badges = Badges::new(Some(file.clone()));
        let own = names(&["mail"]);
        assert_eq!(
            badges.notifications(&own, ""),
            0,
            "no file, no notifications"
        );
        std::fs::write(&file, r#"{"entries":[{"desktopEntry":"mail.desktop"}]}"#).unwrap();
        assert_eq!(badges.notifications(&own, ""), 1);
        std::fs::write(
            &file,
            r#"{"entries":[{"desktopEntry":"mail.desktop"},{"desktopEntry":"mail"}]}"#,
        )
        .unwrap();
        assert_eq!(badges.notifications(&own, ""), 2);
        std::fs::remove_file(&file).unwrap();
        assert_eq!(
            badges.notifications(&own, ""),
            0,
            "a file that goes takes its notifications"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn streams_are_kept_and_a_repeat_is_no_change() {
        let badges = Badges::new(None);
        let stream = Stream {
            desktop_id: "app".to_owned(),
            ..Stream::default()
        };
        assert!(badges.set_streams(vec![stream.clone()]));
        assert!(!badges.set_streams(vec![stream]));
        assert!(badges.playing(&names(&["app"]), ""));
        assert!(badges.set_streams(Vec::new()));
        assert!(!badges.playing(&names(&["app"]), ""));
    }

    #[test]
    fn the_startup_class_is_read_from_the_entry_group_only() {
        let dir =
            std::env::temp_dir().join(format!("bingux-switcher-class-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.desktop");
        std::fs::write(
            &file,
            "[Desktop Action x]\nStartupWMClass=Wrong\n[Desktop Entry]\nName=A\nStartupWMClass=Right\n",
        )
        .unwrap();
        assert_eq!(startup_class(&file), "Right");
        assert_eq!(startup_class(&dir.join("missing.desktop")), "");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
