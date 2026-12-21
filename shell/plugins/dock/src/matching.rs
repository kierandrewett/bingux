//! Which notifications and which audio streams belong to a tile (`MediaMatch.js`).
//!
//! A tile is known by a set of names: its group id, its entry's id and startup class, and the app id of each of its windows,
//! lower case and without `.desktop`. A notification names its application by desktop entry, or, from an older sender, by name.

use std::collections::HashSet;

use crate::groups::Group;

fn normalise(value: &str) -> String {
    value
        .strip_suffix(".desktop")
        .or_else(|| value.strip_suffix(".DESKTOP"))
        .unwrap_or(value)
        .to_lowercase()
}

/// The names a tile answers to. `app_ids` are its windows' app ids.
pub fn identities(group: &Group, app_ids: &[String]) -> HashSet<String> {
    let entry = group.entry.as_ref();
    [group.id.as_str()]
        .into_iter()
        .chain(entry.map(|entry| entry.id.as_str()))
        .chain(entry.map(|entry| entry.startup_class.as_str()))
        .chain(app_ids.iter().map(String::as_str))
        .map(normalise)
        .filter(|name| !name.is_empty())
        .collect()
}

/// A notification, as far as matching goes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Notification {
    pub desktop_entry: String,
    pub app_name: String,
}

/// How many of `notifications` are the tile's: by desktop entry when they have one, else by exactly its name (`notificationsForGroup`).
pub fn notification_count(
    notifications: &[Notification],
    identities: &HashSet<String>,
    entry_name: Option<&str>,
) -> usize {
    notifications
        .iter()
        .filter(|notification| {
            if !notification.desktop_entry.is_empty() {
                return identities.contains(&normalise(&notification.desktop_entry));
            }
            if notification.app_name.is_empty() {
                return false;
            }
            let name = normalise(&notification.app_name);
            identities.contains(&name) || entry_name.is_some_and(|entry| normalise(entry) == name)
        })
        .count()
}

/// What an audio stream says of the program that plays it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stream {
    /// `application.id` or `application.desktop`.
    pub desktop_id: String,
    /// The basename of `application.process.binary`.
    pub binary: String,
    /// `application.name`, else `node.name`.
    pub name: String,
}

/// Whether the stream is the tile's (`matchesAudio`): the desktop id when there is one, else the process, else the name.
pub fn plays(stream: &Stream, identities: &HashSet<String>, entry_name: Option<&str>) -> bool {
    if !stream.desktop_id.is_empty() {
        return identities.contains(&normalise(&stream.desktop_id));
    }
    if !stream.binary.is_empty() {
        let binary = stream.binary.rsplit('/').next().unwrap_or_default();
        return identities.contains(&normalise(binary));
    }
    if stream.name.is_empty() {
        return false;
    }
    identities.contains(&normalise(&stream.name))
        || entry_name.is_some_and(|entry| normalise(entry) == normalise(&stream.name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::Entry;
    use bingux_ui::platform::apps::parse_entry;

    fn group() -> Group {
        let entry = parse_entry(
            "org.example.Mail.desktop",
            "[Desktop Entry]\nType=Application\nName=Mail\nExec=mail\nStartupWMClass=mail-window\n",
        )
        .expect("an entry");
        Group {
            id: "mail-window".to_owned(),
            entry: Some(Entry::new(&entry)),
            ..Group::default()
        }
    }

    fn names() -> HashSet<String> {
        identities(&group(), &["MailApp".to_owned()])
    }

    #[test]
    fn a_tile_answers_to_its_id_its_entry_its_class_and_its_windows_app_ids() {
        let names = names();
        for name in ["mail-window", "org.example.mail", "mailapp"] {
            assert!(names.contains(name), "{name}");
        }
    }

    #[test]
    fn a_notification_is_matched_by_entry_or_by_an_exact_name_when_it_has_no_entry() {
        let names = names();
        let list = [
            Notification {
                desktop_entry: "org.example.Mail.desktop".into(),
                app_name: "x".into(),
            },
            Notification {
                desktop_entry: String::new(),
                app_name: "Mail".into(),
            },
            Notification {
                desktop_entry: String::new(),
                app_name: "Mailbox".into(),
            },
            Notification {
                desktop_entry: "other".into(),
                app_name: "Mail".into(),
            },
        ];
        assert_eq!(notification_count(&list, &names, Some("Mail")), 2);
    }

    #[test]
    fn a_stream_is_matched_by_desktop_id_then_binary_then_name() {
        let names = names();
        let by_id = Stream {
            desktop_id: "org.example.Mail".into(),
            binary: "other".into(),
            ..Stream::default()
        };
        assert!(plays(&by_id, &names, None));
        let wrong_id = Stream {
            desktop_id: "other".into(),
            name: "Mail".into(),
            ..Stream::default()
        };
        assert!(!plays(&wrong_id, &names, Some("Mail")));
        let by_binary = Stream {
            binary: "/usr/bin/mailapp".into(),
            ..Stream::default()
        };
        assert!(plays(&by_binary, &names, None));
        let by_name = Stream {
            name: "Mail".into(),
            ..Stream::default()
        };
        assert!(plays(&by_name, &names, Some("Mail")));
        assert!(!plays(&Stream::default(), &names, Some("Mail")));
    }
}
