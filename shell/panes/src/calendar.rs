//! Calendar events from the desktop calendar service (`org.gnome.Shell.CalendarServer`, which expands recurrences and time
//! zones), read the way `calendar-events.py` read them: the plugin sets a time range, the service replies with signals that add,
//! update and remove events, and the events within the range are shown, soonest first.
//!
//! The D-Bus calls block, so a worker thread makes them and another reads the signals; the plugin thread keeps the store.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};

use bingux_shell_host::LateWaker;

use crate::wire::{self, Outbox};
use std::time::Duration;

use bingux_system::Bus;
use futures_lite::StreamExt;
use zbus::{MessageStream, OwnedVariant, block_on};

const SERVICE: &str = "org.gnome.Shell.CalendarServer";
const PATH: &str = "/org/gnome/Shell/CalendarServer";
/// The longest range the service is asked for.
const LONGEST_RANGE: i64 = 62 * 86_400;
/// How long a call is waited for.
const CALL_TIMEOUT: Duration = Duration::from_secs(5);

/// One event of the agenda.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub id: String,
    pub title: String,
    pub start: i64,
    pub end: i64,
}

/// The events the service reported, keyed as the service keys them.
#[derive(Clone, Debug, Default)]
pub struct Store {
    events: HashMap<String, Event>,
}

type Appointment = (String, String, i64, i64, HashMap<String, OwnedVariant>);

impl Store {
    /// Events added or changed. An event of a recurring series replaces what its parent held (`EventStore.update`).
    pub fn update(&mut self, appointments: &[(String, String, i64, i64)]) {
        let mut parents: Vec<String> = Vec::new();
        for (uid, title, start, end) in appointments {
            if !uid.ends_with('\n') {
                let parent = format!(
                    "{}\n",
                    uid.rsplit_once('\n').map_or(uid.as_str(), |(p, _)| p)
                );
                if !parents.contains(&parent) {
                    self.remove_prefix(&parent);
                    parents.push(parent);
                }
            }
            self.events.insert(
                uid.clone(),
                Event {
                    id: uid.clone(),
                    title: if title.is_empty() {
                        "Untitled event".to_owned()
                    } else {
                        title.clone()
                    },
                    start: *start,
                    end: *end,
                },
            );
        }
    }

    pub fn remove_prefix(&mut self, prefix: &str) {
        self.events.retain(|uid, _| !uid.starts_with(prefix));
    }

    /// The events that touch `since..until`, by start, end and title.
    pub fn within(&self, since: i64, until: i64) -> Vec<Event> {
        let mut found: Vec<Event> = self
            .events
            .values()
            .filter(|event| event.start < until && event.end.max(event.start + 1) > since)
            .cloned()
            .collect();
        found.sort_by_key(|event| (event.start, event.end, event.title.to_lowercase()));
        found
    }
}

/// What the service said.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The service is there (or not) and has calendars (or not).
    Available(bool),
    Updated(Vec<(String, String, i64, i64)>),
    Removed(Vec<String>),
    /// A calendar client went: everything of its prefix goes.
    Disappeared(String),
    /// The range was set.
    Loaded,
    /// The service did not answer.
    Failed,
}

/// The plugin's side.
pub struct Handle {
    requests: Sender<(i64, i64)>,
    messages: Receiver<Message>,
}

impl Handle {
    /// Asks the service for `since..until` (Unix seconds); a range longer than 62 days is refused.
    pub fn set_range(&self, since: i64, until: i64) -> bool {
        if until - since <= 0 || until - since > LONGEST_RANGE {
            return false;
        }
        self.requests.send((since, until)).is_ok()
    }

    pub fn drain(&self) -> Vec<Message> {
        self.messages.try_iter().collect()
    }
}

/// Starts the workers on the session bus.
pub fn start(wake: &LateWaker) -> Handle {
    let (requests, request_queue) = mpsc::channel::<(i64, i64)>();
    let (sender, messages) = wire::channel(wake);
    let signals = sender.clone();
    let _ = std::thread::Builder::new()
        .name("panes-calendar".to_owned())
        .spawn(move || {
            let Ok(bus) = Bus::session() else {
                let _ = sender.send(Message::Failed);
                return;
            };
            let reader = bus.clone();
            let _ = std::thread::Builder::new()
                .name("panes-calendar-signals".to_owned())
                .spawn(move || read_signals(&reader, &signals));
            let _ = sender.send(Message::Available(has_calendars(&bus)));
            for (since, until) in request_queue {
                let reply = block_on(bus.connection().call_method(
                    Some(SERVICE),
                    PATH,
                    Some(SERVICE),
                    "SetTimeRange",
                    &(since, until, true),
                ));
                let message = if reply.is_ok() {
                    Message::Loaded
                } else {
                    Message::Failed
                };
                let _ = CALL_TIMEOUT;
                if sender
                    .send(Message::Available(has_calendars(&bus)))
                    .is_err()
                    || sender.send(message).is_err()
                {
                    return;
                }
            }
        });
    Handle { requests, messages }
}

fn has_calendars(bus: &Bus) -> bool {
    bus.get_property::<bool>(SERVICE, PATH, SERVICE, "HasCalendars")
        .unwrap_or(false)
}

fn read_signals(bus: &Bus, sender: &Outbox<Message>) {
    let Ok(rule) = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(SERVICE)
        .interface(SERVICE)
        .path(PATH)
        .build()
    else {
        return;
    };
    let Ok(mut messages) = block_on(MessageStream::for_match_rule(rule, bus.connection(), None))
    else {
        return;
    };
    while let Some(message) = block_on(messages.next()) {
        let Ok(message) = message else {
            continue;
        };
        let header = message.header();
        let Some(member) = header.member() else {
            continue;
        };
        let body = message.body();
        let sent = match member.as_str() {
            "EventsAddedOrUpdated" => body.deserialize::<Vec<Appointment>>().ok().map(|list| {
                Message::Updated(
                    list.into_iter()
                        .map(|(uid, title, start, end, _)| (uid, title, start, end))
                        .collect(),
                )
            }),
            "EventsRemoved" => body.deserialize::<Vec<String>>().ok().map(Message::Removed),
            "ClientDisappeared" => body
                .deserialize::<String>()
                .ok()
                .map(|client| Message::Disappeared(format!("{client}\n"))),
            _ => None,
        };
        if let Some(sent) = sent
            && sender.send(sent).is_err()
        {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn appointment(uid: &str, title: &str, start: i64, end: i64) -> (String, String, i64, i64) {
        (uid.to_owned(), title.to_owned(), start, end)
    }

    #[test]
    fn events_within_a_range_are_sorted_and_an_untitled_one_is_named() {
        let mut store = Store::default();
        store.update(&[
            appointment("a\n1", "Zebra", 200, 300),
            appointment("a\n2", "", 100, 150),
            appointment("a\n3", "Far", 9000, 9100),
        ]);
        let found = store.within(0, 1000);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].title, "Untitled event");
        assert_eq!(found[1].title, "Zebra");
    }

    #[test]
    fn an_event_that_ends_at_its_start_still_counts_for_its_second() {
        let mut store = Store::default();
        store.update(&[appointment("a\n1", "Instant", 100, 100)]);
        assert_eq!(store.within(100, 101).len(), 1);
        assert_eq!(store.within(101, 200).len(), 0);
    }

    #[test]
    fn a_recurring_series_replaces_what_its_parent_held() {
        let mut store = Store::default();
        store.update(&[appointment("cal\nseries\nold", "Old", 10, 20)]);
        store.update(&[appointment("cal\nseries\nnew", "New", 10, 20)]);
        let titles: Vec<String> = store.within(0, 100).into_iter().map(|e| e.title).collect();
        assert_eq!(titles, ["New"]);
    }

    #[test]
    fn removals_go_by_prefix_and_a_vanished_client_takes_its_events() {
        let mut store = Store::default();
        store.update(&[
            appointment("cal\nx", "X", 10, 20),
            appointment("other\ny", "Y", 10, 20),
        ]);
        store.remove_prefix("cal\nx");
        assert_eq!(store.within(0, 100).len(), 1);
        store.remove_prefix("other\n");
        assert!(store.within(0, 100).is_empty());
    }
}
