//! What the dock reads of the history: how many notifications each sender has in it, and the newest few.
//!
//! The plugin exports [`EXPORT`] and emits [`CHANGED`] after every change of what the export would answer; the contract is in
//! `design/shell.md`, "Notifications". The answer is built here from the model alone, so it is the same text whoever asks and
//! whenever.

use std::cmp::Reverse;

use serde::Serialize;

use crate::model::Entry;

/// The export that answers the senders of the history, as one JSON text.
pub const EXPORT: &str = "bingux.notifications.apps";
/// The event emitted whenever the answer of [`EXPORT`] has changed. It carries no argument: the reader asks again.
pub const CHANGED: &str = "bingux.notifications.changed";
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
}

/// The number a card is named by: the notification service's id while it holds the notification (a `u32`), and for a card
/// restored from an earlier session a number of at least 2^32 made from the card's key, so it never meets a service id. It is
/// the same for the card's whole life, across restarts too.
fn card_id(entry: &Entry) -> i64 {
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
/// [`LATEST`] of them, newest first.
pub fn answer(entries: &[Entry]) -> String {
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
            });
        }
    }
    serde_json::to_string(&Answer {
        version: VERSION,
        groups,
    })
    .unwrap_or_else(|_| format!("{{\"version\":{VERSION},\"groups\":[]}}"))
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
        serde_json::from_str(&answer(entries)).expect("the answer is JSON")
    }

    #[test]
    fn an_empty_history_answers_no_groups() {
        assert_eq!(answer(&[]), r#"{"version":1,"groups":[]}"#);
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
}
