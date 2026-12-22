//! What the badges on a card say: whether the window's application plays sound, and how many notifications it has.
//!
//! Both are the QML's (`AppIcon.qml:29-34`, `MediaMatch.js`). The sound comes from `bingux-audio-meter`, which one plugin of the
//! session runs and tells the others of (`bingux_shell_host::sound`; the dock reads it too). The notifications come from the
//! notifications plugin, which owns the history: its per-sender export and its change event
//! (`bingux_shell_host::notifications`; `design/shell.md`, "Notifications"), the same the dock's badges read. This plugin never
//! reads `history.json`.
//!
//! An application is known by a set of names: its window's application id, its entry's id and its entry's startup class, lower
//! case and without `.desktop`. A stream names its application by `application.id`, else by the program that plays it, else by
//! its name; a notification names it by desktop entry, or, from an older sender with none, by exactly its name.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::Path;

pub use bingux_shell_host::sound::Stream;
use serde_json::Value;

use crate::apps::AppInfo;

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

/// Whether the application known by `names` (and, apart from its case, by `entry_name`) plays `stream` (`matchesAudio`): by the
/// stream's `application.id` when it has one, else by the program that plays it, else by its name.
fn plays(stream: &Stream, names: &HashSet<String>, entry_name: &str) -> bool {
    if !stream.desktop_id.is_empty() {
        return names.contains(&normalise(&stream.desktop_id));
    }
    if !stream.binary.is_empty() {
        let binary = stream.binary.rsplit('/').next().unwrap_or_default();
        return names.contains(&normalise(binary));
    }
    if stream.name.is_empty() {
        return false;
    }
    names.contains(&normalise(&stream.name))
        || (!entry_name.is_empty() && normalise(entry_name) == normalise(&stream.name))
}

/// A sender of notifications, as far as matching goes: one entry of `groups` in the notifications plugin's answer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sender {
    pub desktop_entry: String,
    pub app_name: String,
    /// How many of its notifications the history holds.
    pub unread: u32,
}

impl Sender {
    /// Whether the application known by `names` and `entry_name` is the sender (`notificationsForGroup`): by desktop entry when it
    /// has one, else by exactly the application's name.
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

/// The senders an answer of the notifications plugin's `bingux.notifications.apps` lists (`{"version": 1, "groups":
/// [{"desktop_entry", "app_name", "unread", ..}]}`); none for text that is not an answer. Keys it does not know are ignored.
pub fn parse_senders(text: &str) -> Vec<Sender> {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let field = |group: &Value, key: &str| group[key].as_str().unwrap_or_default().to_owned();
    value["groups"]
        .as_array()
        .map(|groups| {
            groups
                .iter()
                .map(|group| Sender {
                    desktop_entry: field(group, "desktop_entry"),
                    app_name: field(group, "app_name"),
                    unread: group["unread"]
                        .as_u64()
                        .map_or(0, |count| u32::try_from(count).unwrap_or(u32::MAX)),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// What the badges are drawn from.
#[derive(Default)]
pub struct Badges {
    streams: RefCell<Vec<Stream>>,
    senders: RefCell<Vec<Sender>>,
}

impl Badges {
    /// Badges with no sound and no notifications.
    pub fn new() -> Self {
        Self::default()
    }

    /// The playing streams are now `streams`. True when that is a change.
    pub fn set_streams(&self, streams: Vec<Stream>) -> bool {
        self.streams.replace(streams.clone()) != streams
    }

    /// The notifications plugin's senders are now `senders`. True when that is a change.
    pub fn set_notifications(&self, senders: Vec<Sender>) -> bool {
        self.senders.replace(senders.clone()) != senders
    }

    /// Whether the application plays sound.
    pub fn playing(&self, names: &HashSet<String>, entry_name: &str) -> bool {
        self.streams
            .borrow()
            .iter()
            .any(|stream| plays(stream, names, entry_name))
    }

    /// How many notifications the application has: the count of every sender that is the application.
    pub fn notifications(&self, names: &HashSet<String>, entry_name: &str) -> u32 {
        self.senders
            .borrow()
            .iter()
            .filter(|sender| sender.is_of(names, entry_name))
            .fold(0, |sum, sender| sum.saturating_add(sender.unread))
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
    use bingux_shell_host::sound::parse_streams;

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
        let matched: Vec<bool> = streams
            .iter()
            .map(|stream| plays(stream, &own, ""))
            .collect();
        assert_eq!(matched, [true, true, true, false, false, false]);
        assert!(
            plays(&streams[4], &names(&["a"]), "Unrelated"),
            "the entry's name matches a stream's name"
        );
    }

    #[test]
    fn a_sender_is_matched_by_entry_or_by_an_exact_name_when_it_has_no_entry() {
        let own = names(&["org.example.mail"]);
        let senders = parse_senders(
            r#"{"version":1,"groups":[
                {"desktop_entry":"org.example.Mail.desktop","app_name":"x","unread":3},
                {"desktop_entry":"","app_name":"Mail","unread":2},
                {"app_name":"Mailbox","unread":7},
                {"desktop_entry":"other","app_name":"Mail","unread":5},
                {"desktop_entry":"","app_name":"","unread":9}]}"#,
        );
        assert_eq!(senders.len(), 5);
        let count: u32 = senders
            .iter()
            .filter(|sender| sender.is_of(&own, "Mail"))
            .map(|sender| sender.unread)
            .sum();
        assert_eq!(
            count, 5,
            "the group with the entry and the one named exactly"
        );
    }

    #[test]
    fn an_answer_that_is_not_one_has_no_senders() {
        assert!(parse_senders("").is_empty());
        assert!(parse_senders("{}").is_empty());
        assert!(parse_senders("[1]").is_empty());
        let counts = parse_senders(r#"{"groups":[{"unread":-1},{"unread":"x"},{"unread":4}]}"#);
        assert_eq!(
            counts
                .iter()
                .map(|sender| sender.unread)
                .collect::<Vec<_>>(),
            [0, 0, 4]
        );
    }

    #[test]
    fn the_counts_of_every_group_that_matches_are_added_and_a_repeat_is_no_change() {
        let badges = Badges::new();
        let own = names(&["mail"]);
        assert_eq!(
            badges.notifications(&own, ""),
            0,
            "nothing said, nothing shown"
        );
        let said = parse_senders(
            r#"{"groups":[{"desktop_entry":"mail.desktop","unread":1},{"desktop_entry":"mail","app_name":"x","unread":2}]}"#,
        );
        assert!(badges.set_notifications(said.clone()));
        assert!(!badges.set_notifications(said));
        assert_eq!(badges.notifications(&own, ""), 3);
        assert!(badges.set_notifications(Vec::new()));
        assert_eq!(
            badges.notifications(&own, ""),
            0,
            "a history that was cleared"
        );
    }

    #[test]
    fn streams_are_kept_and_a_repeat_is_no_change() {
        let badges = Badges::new();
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
