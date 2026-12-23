//! What the dock reads of the history: how many notifications each sender has in it, and the newest few with what a card of
//! the dock's menu shows.
//!
//! The plugin exports [`EXPORT`] and emits [`CHANGED`] after every change of what the export would answer; the contract is in
//! `design/shell.md`, "Notifications". The answer is built here from the model and from whether a click on a card does
//! something, so it is the same text whoever asks and whenever.

use std::cmp::Reverse;

use serde::Serialize;

use crate::model::Entry;

/// The export that answers the senders of the history, as one JSON text.
pub const EXPORT: &str = "bingux.notifications.apps";
/// The event emitted whenever the answer of [`EXPORT`] has changed. It carries no argument: the reader asks again.
pub const CHANGED: &str = "bingux.notifications.changed";
/// The export that dismisses a card of the answer, as its close button does: its id.
pub const DISMISS: &str = "bingux.notifications.dismiss";
/// The export that clicks a card of the answer or presses one of its buttons: its id and the button's key, or `default`.
pub const INVOKE: &str = "bingux.notifications.invoke";
/// The answer's `version`. A key is only ever added under the same version; removing or retyping one raises it.
pub const VERSION: u32 = 1;
/// The most cards of one sender an answer lists.
pub const LATEST: usize = 5;

#[derive(Serialize)]
struct Answer<'a> {
    version: u32,
    groups: Vec<Group<'a>>,
}

#[derive(Serialize)]
struct Group<'a> {
    desktop_entry: &'a str,
    app_name: &'a str,
    unread: usize,
    latest: Vec<Card<'a>>,
}

#[derive(Serialize)]
struct Card<'a> {
    id: i64,
    summary: &'a str,
    body: &'a str,
    icon: &'a str,
    time_ms: i64,
    /// What the card's header says: the application's name, else its desktop entry.
    app_name: &'a str,
    /// `HH:mm` and the longer form a screen reader reads.
    time: String,
    time_spoken: String,
    /// The picture's file, and whether the card draws it wide.
    image: Option<String>,
    large_image: bool,
    /// The sender's buttons, without its default action.
    actions: Vec<Action<'a>>,
    /// A click on the card does something (`bingux.notifications.invoke` with `default`).
    clickable: bool,
}

#[derive(Serialize)]
struct Action<'a> {
    key: &'a str,
    label: &'a str,
}

/// The number a card is named by: the notification service's id while it holds the notification (a `u32`), and for a card
/// restored from an earlier session a number of at least 2^32 made from the card's key, so it never meets a service id. It is
/// the same for the card's whole life, across restarts too.
pub fn card_id(entry: &Entry) -> i64 {
    match entry.id {
        Some(id) => i64::from(id),
        None => {
            // FNV-1a over the key, folded to 32 bits.
            let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
            for byte in entry.key.bytes() {
                hash ^= u64::from(byte);
                hash = hash.wrapping_mul(0x0100_0000_01b3);
            }
            (1_i64 << 32) | i64::from((hash ^ (hash >> 32)) as u32)
        }
    }
}

/// The answer of [`EXPORT`] for the history `entries`: one group for each distinct (desktop entry, application name) pair, the
/// strings exactly as the senders gave them, ordered by their newest entry, each with the number of its entries and at most
/// [`LATEST`] of them, newest first. `clickable` says whether a click on an entry's card does something.
pub fn answer(entries: &[Entry], clickable: &dyn Fn(&Entry) -> bool) -> String {
    // Newest first by time; entries of one millisecond keep the history's own order.
    let mut newest_first: Vec<&Entry> = entries.iter().collect();
    newest_first.sort_by_key(|entry| Reverse(entry.received_ms));
    let mut groups: Vec<Group> = Vec::new();
    for entry in newest_first {
        let at = match groups
            .iter()
            .position(|g| g.desktop_entry == entry.desktop_entry && g.app_name == entry.app_name)
        {
            Some(at) => at,
            None => {
                groups.push(Group {
                    desktop_entry: &entry.desktop_entry,
                    app_name: &entry.app_name,
                    unread: 0,
                    latest: Vec::new(),
                });
                groups.len() - 1
            }
        };
        let group = &mut groups[at];
        group.unread += 1;
        if group.latest.len() < LATEST {
            group.latest.push(Card {
                id: card_id(entry),
                summary: &entry.summary,
                body: &entry.body,
                icon: &entry.app_icon,
                time_ms: entry.received_ms,
                app_name: if entry.app_name.is_empty() {
                    &entry.desktop_entry
                } else {
                    &entry.app_name
                },
                time: crate::clock::hours_minutes(entry.received_ms),
                time_spoken: crate::clock::spoken(entry.received_ms),
                image: entry
                    .image
                    .as_ref()
                    .map(|path| path.to_string_lossy().into_owned()),
                large_image: crate::model::large_image(
                    &entry.app_name,
                    &entry.summary,
                    &entry.desktop_entry,
                ),
                actions: entry
                    .actions
                    .iter()
                    .map(|action| Action {
                        key: &action.key,
                        label: &action.label,
                    })
                    .collect(),
                clickable: clickable(entry),
            });
        }
    }
    serde_json::to_string(&Answer {
        version: VERSION,
        groups,
    })
    .unwrap_or_else(|_| format!("{{\"version\":{VERSION},\"groups\":[]}}"))
}

/// The answer of `notifications::list`: every card of the history, newest first, whole (the senders' answer holds at most
/// [`LATEST`] cards of a sender). `id` is the number the dismiss and invoke exports take, `app` the header the card shows, and
/// each button an `id` (its key) and its `text`.
pub fn list(entries: &[Entry]) -> String {
    let mut newest_first: Vec<&Entry> = entries.iter().collect();
    newest_first.sort_by_key(|entry| Reverse(entry.received_ms));
    let notifications: Vec<serde_json::Value> = newest_first
        .into_iter()
        .map(|entry| {
            serde_json::json!({
                "id": card_id(entry),
                "app": if entry.app_name.is_empty() { &entry.desktop_entry } else { &entry.app_name },
                "summary": entry.summary,
                "body": entry.body,
                "actions": entry
                    .actions
                    .iter()
                    .map(|action| serde_json::json!({ "id": action.key, "text": action.label }))
                    .collect::<Vec<_>>(),
            })
        })
        .collect();
    serde_json::json!({ "notifications": notifications }).to_string()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use super::*;
    use crate::model::Urgency;

    fn entry(key: &str, id: Option<u32>, entry: &str, app: &str, at: i64) -> Entry {
        Entry {
            key: key.to_owned(),
            id,
            app_name: app.to_owned(),
            desktop_entry: entry.to_owned(),
            app_icon: "mail-unread".to_owned(),
            summary: format!("summary {key}"),
            body: format!("body {key}"),
            image: None::<PathBuf>,
            urgency: Urgency::Normal,
            actions: Vec::new(),
            default_action: false,
            received_ms: at,
            toast: false,
            timeout: None,
            deadline: None,
            remaining: Duration::ZERO,
            paused: false,
            open: true,
            persistent: false,
        }
    }

    fn parsed(entries: &[Entry]) -> serde_json::Value {
        serde_json::from_str(&answer(entries, &|_| false)).expect("the answer is JSON")
    }

    #[test]
    fn an_empty_history_answers_no_groups() {
        assert_eq!(answer(&[], &|_| false), r#"{"version":1,"groups":[]}"#);
    }

    #[test]
    fn a_card_carries_what_the_docks_menu_draws_of_it() {
        let mut with_buttons = entry("s:1", Some(1), "org.example.Mail", "", 1_700_000_000_000);
        with_buttons.actions = vec![
            crate::model::Action {
                key: "reply".to_owned(),
                label: "Reply".to_owned(),
            },
            crate::model::Action {
                key: "archive".to_owned(),
                label: "Archive".to_owned(),
            },
        ];
        with_buttons.image = Some(PathBuf::from("/tmp/picture.png"));
        let plain = entry("s:2", Some(2), "", "Chat", 1_699_999_000_000);
        let text = answer(&[with_buttons, plain], &|entry| entry.key == "s:1");
        let value: serde_json::Value = serde_json::from_str(&text).expect("JSON");
        let card = &value["groups"][0]["latest"][0];
        assert_eq!(
            card["app_name"], "org.example.Mail",
            "the header falls back to the desktop entry"
        );
        assert_eq!(card["actions"][0]["key"], "reply");
        assert_eq!(card["actions"][1]["label"], "Archive");
        assert_eq!(card["image"], "/tmp/picture.png");
        assert_eq!(card["large_image"], false);
        assert_eq!(card["clickable"], true);
        let time = card["time"].as_str().expect("a time");
        assert!(
            time.len() == 5 && time.as_bytes()[2] == b':',
            "HH:mm: {time}"
        );
        assert!(
            card["time_spoken"]
                .as_str()
                .is_some_and(|spoken| spoken.contains(time)),
            "{card}"
        );
        let other = &value["groups"][1]["latest"][0];
        assert_eq!(other["app_name"], "Chat");
        assert_eq!(other["image"], serde_json::Value::Null);
        assert_eq!(other["actions"], serde_json::json!([]));
        assert_eq!(other["clickable"], false);
    }

    #[test]
    fn a_sender_is_a_desktop_entry_and_a_name_exactly_as_given_with_its_count_and_newest_cards() {
        let entries = [
            entry("s:3", Some(3), "org.example.Mail", "Mail", 300),
            entry("s:2", Some(2), "", "Chat", 200),
            entry("s:1", Some(1), "org.example.Mail", "Mail", 100),
            entry("s:4", Some(4), "org.example.Mail.desktop", "Mail", 50),
        ];
        let value = parsed(&entries);
        assert_eq!(value["version"], 1);
        let groups = value["groups"].as_array().expect("groups");
        assert_eq!(
            groups.len(),
            3,
            "Mail, Chat, and Mail with a .desktop ending"
        );
        assert_eq!(groups[0]["desktop_entry"], "org.example.Mail");
        assert_eq!(groups[0]["app_name"], "Mail");
        assert_eq!(groups[0]["unread"], 2);
        assert_eq!(groups[0]["latest"][0]["id"], 3);
        assert_eq!(groups[0]["latest"][0]["summary"], "summary s:3");
        assert_eq!(groups[0]["latest"][0]["body"], "body s:3");
        assert_eq!(groups[0]["latest"][0]["icon"], "mail-unread");
        assert_eq!(groups[0]["latest"][0]["time_ms"], 300);
        assert_eq!(groups[0]["latest"][1]["id"], 1, "newest first");
        assert_eq!(
            groups[1]["desktop_entry"], "",
            "none given is the empty string"
        );
        assert_eq!(groups[1]["app_name"], "Chat");
        assert_eq!(
            groups[2]["desktop_entry"], "org.example.Mail.desktop",
            "the strings are not normalised"
        );
    }

    #[test]
    fn groups_follow_their_newest_entry_whatever_order_the_history_is_held_in() {
        let entries = [
            entry("s:1", Some(1), "a", "A", 100),
            entry("s:2", Some(2), "b", "B", 900),
            entry("s:3", Some(3), "a", "A", 500),
        ];
        let value = parsed(&entries);
        let names: Vec<_> = value["groups"]
            .as_array()
            .expect("groups")
            .iter()
            .map(|g| g["app_name"].as_str().unwrap_or_default().to_owned())
            .collect();
        assert_eq!(names, ["B", "A"]);
        assert_eq!(value["groups"][1]["latest"][0]["id"], 3);
    }

    #[test]
    fn a_sender_lists_five_cards_and_counts_them_all() {
        let entries: Vec<Entry> = (1..=8)
            .map(|n| entry(&format!("s:{n}"), Some(n), "m", "Mail", i64::from(n) * 10))
            .collect();
        let value = parsed(&entries);
        assert_eq!(value["groups"][0]["unread"], 8);
        let latest = value["groups"][0]["latest"].as_array().expect("latest");
        assert_eq!(latest.len(), LATEST);
        assert_eq!(latest[0]["id"], 8);
        assert_eq!(latest[4]["id"], 4);
    }

    #[test]
    fn a_restored_card_is_named_by_its_key_with_a_number_no_service_id_can_be() {
        let restored = entry("old-session:7", None, "m", "Mail", 1);
        let id = card_id(&restored);
        assert!((1_i64 << 32..1_i64 << 33).contains(&id), "{id}");
        assert_eq!(id, card_id(&restored), "the same every time");
        assert_ne!(id, card_id(&entry("old-session:8", None, "m", "Mail", 1)));
        assert_eq!(
            card_id(&entry("s:7", Some(u32::MAX), "m", "Mail", 1)),
            i64::from(u32::MAX)
        );
    }

    #[test]
    fn the_list_holds_every_card_newest_first_with_its_buttons() {
        let mut first = entry("s:1", Some(1), "org.example.Mail", "Mail", 100);
        first.actions = vec![crate::model::Action {
            key: "reply".to_owned(),
            label: "Reply".to_owned(),
        }];
        let mut entries = vec![first];
        for at in 2..9 {
            entries.push(entry(
                &format!("s:{at}"),
                Some(at),
                "",
                "Chat",
                i64::from(at) * 100,
            ));
        }
        let value: serde_json::Value = serde_json::from_str(&list(&entries)).expect("JSON");
        let cards = value["notifications"].as_array().expect("cards");
        assert_eq!(cards.len(), 8, "more than the five a sender's answer holds");
        assert_eq!(cards[0]["id"], 8);
        assert_eq!(cards[7]["id"], 1);
        assert_eq!(cards[7]["app"], "Mail");
        assert_eq!(cards[7]["summary"], "summary s:1");
        assert_eq!(cards[7]["actions"][0]["id"], "reply");
        assert_eq!(cards[7]["actions"][0]["text"], "Reply");
        assert_eq!(list(&[]), r#"{"notifications":[]}"#);
    }
}
