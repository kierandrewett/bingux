//! The notifications the shell holds: toasts on screen and the history, and the rules that move one between them.
//!
//! Nothing here touches a bus, a clock or a screen: time is an argument and each change says what happened, so the
//! rules of `NotificationState.qml` run under test with a made-up clock.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// The shortest a toast stays (`NotificationState.minTimeoutMs`).
pub const MIN_TIMEOUT: Duration = Duration::from_millis(4000);
/// The longest a toast stays (`NotificationState.maxTimeoutMs`).
pub const MAX_TIMEOUT: Duration = Duration::from_millis(20000);
/// How many actions are looked at, and how many buttons are kept.
const SCANNED_ACTIONS: usize = 32;
const KEPT_ACTIONS: usize = 8;

/// One button of a notification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Action {
    pub key: String,
    pub label: String,
}

/// How much a notification matters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Urgency {
    Low,
    #[default]
    Normal,
    Critical,
}

/// What the sender said, as the service gives it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Incoming {
    pub id: u32,
    pub app_name: String,
    pub desktop_entry: String,
    pub app_icon: String,
    pub summary: String,
    pub body: String,
    pub urgency: Urgency,
    pub actions: Vec<Action>,
    /// The picture's file, when the sender gave one and it was saved.
    pub image: Option<PathBuf>,
    /// The sender's timeout in milliseconds: -1 for the default, 0 for none.
    pub expire_ms: i64,
}

/// A notification of the shell: a toast while `toast` is set, and always a card of the history.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// Names it across restarts: a session token and the service's id, or the one it was restored with.
    pub key: String,
    /// The service's id while the service holds it; `None` for a restored card.
    pub id: Option<u32>,
    pub app_name: String,
    pub desktop_entry: String,
    pub app_icon: String,
    pub summary: String,
    pub body: String,
    pub image: Option<PathBuf>,
    pub urgency: Urgency,
    /// The buttons, without the default action.
    pub actions: Vec<Action>,
    /// The sender's `default` action is there: a click on the card invokes it.
    pub default_action: bool,
    /// Unix milliseconds.
    pub received_ms: i64,
    /// On screen as a toast.
    pub toast: bool,
    /// How long the toast stays; `None` for one that stays until it is dismissed.
    pub timeout: Option<Duration>,
    /// When the toast goes: `None` while paused or when it stays.
    pub deadline: Option<Instant>,
    /// What is left of the time while the toast is paused.
    pub remaining: Duration,
    pub paused: bool,
    /// The service still holds the notification, so its buttons work.
    pub open: bool,
    /// The toast stays until it is dismissed: the sender asked for no timeout, or it arrived while the user was away
    /// (`NotificationState.qml`'s `persistent`), and an update keeps it.
    pub persistent: bool,
}

impl Entry {
    /// The key a group of the history is made under (`appKey`).
    pub fn group_key(&self) -> String {
        let entry = self
            .desktop_entry
            .strip_suffix(".desktop")
            .unwrap_or(&self.desktop_entry);
        if !entry.is_empty() {
            entry.to_owned()
        } else if !self.app_name.is_empty() {
            self.app_name.clone()
        } else {
            format!("notification-{}", self.key)
        }
    }

    /// How much of the toast's time has gone, 0 to 1.
    pub fn elapsed(&self, now: Instant) -> Option<f32> {
        let timeout = self.timeout?;
        let remaining = match self.deadline {
            Some(deadline) => deadline.saturating_duration_since(now),
            None => self.remaining,
        };
        Some((1.0 - remaining.as_secs_f32() / timeout.as_secs_f32()).clamp(0.0, 1.0))
    }
}

/// Replaces control characters with spaces, trims, and cuts to `limit` characters with `...` (`boundedText`).
pub fn bounded(text: &str, limit: usize) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let cleaned = cleaned.trim();
    if cleaned.chars().count() <= limit {
        cleaned.to_owned()
    } else {
        let kept: String = cleaned.chars().take(limit.saturating_sub(3)).collect();
        format!("{kept}...")
    }
}

/// How long a toast stays (`timeoutFor`): the time to read it, at least 4 s and at most 20 s, longer if the sender asked.
/// `None` for a sender that asked for no timeout.
pub fn timeout_for(summary: &str, body: &str, expire_ms: i64) -> Option<Duration> {
    if expire_ms == 0 {
        return None;
    }
    let text = format!("{summary} {body}");
    let words = text.split_whitespace().count() as u64;
    let characters = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .count() as u64;
    let reading = 1500 + (words * 300).max(characters * 60);
    let requested = if expire_ms > 0 { expire_ms as u64 } else { 0 };
    let ms = reading.max(requested).clamp(
        MIN_TIMEOUT.as_millis() as u64,
        MAX_TIMEOUT.as_millis() as u64,
    );
    Some(Duration::from_millis(ms))
}

/// Splits a sender's actions into the default one and the buttons (`projectActions`).
pub fn project_actions(actions: &[Action]) -> (bool, Vec<Action>) {
    let mut default = false;
    let mut buttons = Vec::new();
    for action in actions.iter().take(SCANNED_ACTIONS) {
        if action.key == "default" {
            default = true;
        } else if buttons.len() < KEPT_ACTIONS {
            buttons.push(Action {
                key: action.key.clone(),
                label: bounded(&action.label, 128),
            });
        }
    }
    (default, buttons)
}

/// What a change did, for the surfaces to follow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// A toast should appear (or be updated in place).
    Toast(String),
    /// A toast should go, and the entry stays in the history.
    Archived(String),
    /// An entry left the history.
    Removed(String),
    /// Something about an entry that shows changed.
    Updated(String),
}

/// The shell's notifications, newest first.
#[derive(Debug, Default)]
pub struct Model {
    pub entries: Vec<Entry>,
    pub do_not_disturb: bool,
    /// The user has been away for two minutes (`SessionActivity.qml`): what arrives now stays on screen.
    pub away: bool,
    session: String,
    next_synthetic: i64,
}

impl Model {
    /// A model for the session named `session` (what makes a key unique across restarts).
    pub fn new(session: &str) -> Self {
        Self {
            entries: Vec::new(),
            do_not_disturb: false,
            away: false,
            session: session.to_owned(),
            next_synthetic: -1,
        }
    }

    pub fn get(&self, key: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.key == key)
    }

    pub fn by_id(&self, id: u32) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == Some(id))
    }

    fn position_of_id(&self, id: u32) -> Option<usize> {
        self.entries.iter().position(|e| e.id == Some(id))
    }

    /// A notification arrived, or the sender sent it again under its id.
    pub fn received(&mut self, incoming: Incoming, received_ms: i64, now: Instant) -> Vec<Change> {
        let (default_action, actions) = project_actions(&incoming.actions);
        let summary = bounded(&incoming.summary, 256);
        let body = bounded(&incoming.body, 2048);
        let sender_timeout = timeout_for(&summary, &body, incoming.expire_ms);
        let previous = self
            .position_of_id(incoming.id)
            .map(|at| self.entries.remove(at));
        let persistent = sender_timeout.is_none()
            || self.away
            || previous.as_ref().is_some_and(|p| p.persistent);
        let timeout = if persistent { None } else { sender_timeout };
        let toast =
            !self.do_not_disturb && previous.as_ref().is_none_or(|p| p.toast || p.id.is_some());
        let entry = Entry {
            key: previous.as_ref().map_or_else(
                || format!("{}:{}", self.session, incoming.id),
                |p| p.key.clone(),
            ),
            id: Some(incoming.id),
            app_name: bounded(&incoming.app_name, 128),
            desktop_entry: bounded(&incoming.desktop_entry, 128),
            app_icon: bounded(&incoming.app_icon, 256),
            summary,
            body,
            image: incoming.image,
            urgency: incoming.urgency,
            actions,
            default_action,
            received_ms: previous.as_ref().map_or(received_ms, |p| p.received_ms),
            toast,
            timeout,
            deadline: if toast {
                timeout.map(|t| now + t)
            } else {
                None
            },
            remaining: timeout.unwrap_or_default(),
            paused: previous.as_ref().is_some_and(|p| p.paused),
            persistent,
            open: true,
        };
        let mut entry = entry;
        if entry.paused && entry.toast {
            entry.deadline = None;
        }
        let key = entry.key.clone();
        let toast = entry.toast;
        self.entries.insert(0, entry);
        vec![if toast {
            Change::Toast(key)
        } else {
            Change::Updated(key)
        }]
    }

    /// The service closed notification `id`. An expiry keeps the card in the history without buttons, since the sender was
    /// told. Any other close removes the card: the sender closed it, or the user acted on it (an action closes a
    /// notification that is not resident).
    pub fn closed(&mut self, id: u32, expired: bool) -> Vec<Change> {
        let Some(at) = self.position_of_id(id) else {
            return Vec::new();
        };
        if !expired {
            let entry = self.entries.remove(at);
            return vec![Change::Removed(entry.key)];
        }
        let entry = &mut self.entries[at];
        entry.open = false;
        entry.actions.clear();
        entry.default_action = false;
        vec![Change::Updated(entry.key.clone())]
    }

    /// Takes the toast off the screen and keeps the card (`archive`).
    pub fn archive(&mut self, key: &str) -> Vec<Change> {
        match self.entries.iter_mut().find(|e| e.key == key && e.toast) {
            Some(entry) => {
                entry.toast = false;
                entry.deadline = None;
                vec![Change::Archived(key.to_owned())]
            }
            None => Vec::new(),
        }
    }

    /// Takes every toast off the screen.
    pub fn archive_toasts(&mut self) -> Vec<Change> {
        let keys: Vec<String> = self
            .entries
            .iter()
            .filter(|e| e.toast)
            .map(|e| e.key.clone())
            .collect();
        keys.iter().flat_map(|key| self.archive(key)).collect()
    }

    /// Removes the card; the caller tells the sender when `id` is returned.
    pub fn remove(&mut self, key: &str) -> Option<(Vec<Change>, Option<u32>)> {
        let at = self.entries.iter().position(|e| e.key == key)?;
        let entry = self.entries.remove(at);
        Some((
            vec![Change::Removed(entry.key)],
            entry.id.filter(|_| entry.open),
        ))
    }

    /// The session has been idle for two minutes, or the user is back. Toasts already on screen are not changed.
    pub fn set_away(&mut self, away: bool) {
        self.away = away;
    }

    /// Do Not Disturb changed. Turning it on hides every toast.
    pub fn set_do_not_disturb(&mut self, on: bool) -> Vec<Change> {
        let was = std::mem::replace(&mut self.do_not_disturb, on);
        if on && !was {
            self.archive_toasts()
        } else {
            Vec::new()
        }
    }

    /// Stops or restarts a toast's clock (hover, press, swipe).
    pub fn set_paused(&mut self, key: &str, paused: bool, now: Instant) {
        let Some(entry) = self.entries.iter_mut().find(|e| e.key == key && e.toast) else {
            return;
        };
        if entry.paused == paused {
            return;
        }
        entry.paused = paused;
        if paused {
            if let Some(deadline) = entry.deadline.take() {
                entry.remaining = deadline.saturating_duration_since(now);
            }
        } else if entry.timeout.is_some() {
            entry.deadline = Some(now + entry.remaining);
        }
    }

    /// Archives the toasts whose time is up and returns what changed.
    pub fn expire(&mut self, now: Instant) -> Vec<Change> {
        let due: Vec<String> = self
            .entries
            .iter()
            .filter(|e| e.toast && e.deadline.is_some_and(|d| d <= now))
            .map(|e| e.key.clone())
            .collect();
        due.iter().flat_map(|key| self.archive(key)).collect()
    }

    /// When the next toast is due.
    pub fn next_deadline(&self) -> Option<Instant> {
        self.entries
            .iter()
            .filter(|e| e.toast)
            .filter_map(|e| e.deadline)
            .min()
    }

    /// The toasts, newest first.
    pub fn toasts(&self) -> Vec<&Entry> {
        self.entries.iter().filter(|e| e.toast).collect()
    }

    /// The history's groups: entries by group key, groups ordered by their newest card.
    pub fn groups(&self) -> Vec<(String, Vec<&Entry>)> {
        let mut groups: Vec<(String, Vec<&Entry>)> = Vec::new();
        for entry in &self.entries {
            let key = entry.group_key();
            match groups.iter_mut().find(|(k, _)| *k == key) {
                Some((_, cards)) => cards.push(entry),
                None => groups.push((key, vec![entry])),
            }
        }
        groups
    }

    /// Adds the cards of a saved history that this session does not know (`History.restore`).
    pub fn restore(&mut self, saved: Vec<Saved>) {
        let known: Vec<String> = self.entries.iter().map(|e| e.key.clone()).collect();
        for saved in saved {
            if known.contains(&saved.key) {
                continue;
            }
            let id = if saved.session == self.session {
                Some(saved.source_id)
            } else {
                None
            };
            let _ = id;
            self.entries.push(Entry {
                key: saved.key,
                id: None,
                app_name: saved.app_name,
                desktop_entry: saved.desktop_entry,
                app_icon: saved.app_icon,
                summary: saved.summary,
                body: saved.body,
                image: saved.image.map(PathBuf::from),
                urgency: Urgency::Normal,
                actions: Vec::new(),
                default_action: false,
                received_ms: saved.received_at,
                toast: false,
                timeout: None,
                deadline: None,
                remaining: Duration::ZERO,
                paused: false,
                open: false,
                persistent: false,
            });
            self.next_synthetic -= 1;
        }
        self.entries
            .sort_by_key(|e| std::cmp::Reverse(e.received_ms));
    }

    /// What `history.json` keeps.
    pub fn saved(&self) -> Vec<Saved> {
        self.entries
            .iter()
            .map(|e| Saved {
                key: e.key.clone(),
                session: self.session.clone(),
                source_id: e.id.unwrap_or(0),
                received_at: e.received_ms,
                app_name: e.app_name.clone(),
                desktop_entry: e.desktop_entry.clone(),
                app_icon: e.app_icon.clone(),
                summary: e.summary.clone(),
                body: e.body.clone(),
                image: e.image.as_ref().map(|p| p.to_string_lossy().into_owned()),
            })
            .collect()
    }
}

/// One card of `history.json` (`NotificationHistory.js`): no buttons are kept.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Saved {
    pub key: String,
    pub session: String,
    pub source_id: u32,
    pub received_at: i64,
    pub app_name: String,
    pub desktop_entry: String,
    pub app_icon: String,
    pub summary: String,
    pub body: String,
    #[serde(default)]
    pub image: Option<String>,
}

/// The file's content: `{version: 1, entries: [...]}`.
#[derive(Serialize, Deserialize)]
struct File {
    version: u32,
    entries: Vec<Saved>,
}

/// The text of `history.json` for `entries`.
pub fn encode(entries: &[Saved]) -> String {
    serde_json::to_string(&File {
        version: 1,
        entries: entries.to_vec(),
    })
    .unwrap_or_default()
}

/// The cards in a `history.json`; a file that does not parse holds none.
pub fn decode(text: &str) -> Vec<Saved> {
    serde_json::from_str::<File>(text)
        .ok()
        .filter(|file| file.version == 1)
        .map(|file| file.entries)
        .unwrap_or_default()
}

/// Whether a notification's picture is drawn wide (`History.largeImage`).
pub fn large_image(app_name: &str, summary: &str, desktop_entry: &str) -> bool {
    let named = |text: &str| {
        let lower = text.to_lowercase();
        ["screenshot", "screen capture", "screen recording"]
            .iter()
            .any(|word| lower.contains(word))
    };
    let entry = desktop_entry.to_lowercase();
    named(app_name)
        || named(summary)
        || [".spectacle", ".flameshot", ".gnome-screenshot", ".capture"]
            .iter()
            .any(|end| entry.ends_with(end))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn incoming(id: u32, summary: &str) -> Incoming {
        Incoming {
            id,
            app_name: "Files".into(),
            summary: summary.into(),
            expire_ms: -1,
            ..Incoming::default()
        }
    }

    #[test]
    fn a_short_message_stays_four_seconds_and_a_long_one_longer() {
        assert_eq!(timeout_for("Hi", "", -1), Some(MIN_TIMEOUT));
        let reading = timeout_for(
            "Download finished",
            "report.pdf (2.1 MB) was saved to Downloads",
            -1,
        );
        assert_eq!(reading, Some(Duration::from_millis(5100)));
        assert_eq!(timeout_for("x", "", 30000), Some(MAX_TIMEOUT));
        assert_eq!(timeout_for("x", "", 0), None);
    }

    #[test]
    fn expiry_archives_the_toast_and_keeps_the_card() {
        let now = Instant::now();
        let mut model = Model::new("s");
        model.received(incoming(1, "Hi"), 1000, now);
        assert_eq!(model.toasts().len(), 1);
        assert!(model.expire(now + Duration::from_millis(3999)).is_empty());
        assert_eq!(
            model.expire(now + MIN_TIMEOUT),
            vec![Change::Archived("s:1".into())]
        );
        assert_eq!(model.entries.len(), 1);
        assert!(model.toasts().is_empty());
    }

    #[test]
    fn hover_stops_the_clock_and_leaving_restarts_it() {
        let now = Instant::now();
        let mut model = Model::new("s");
        model.received(incoming(1, "Hi"), 0, now);
        model.set_paused("s:1", true, now + Duration::from_secs(3));
        assert!(model.expire(now + Duration::from_secs(60)).is_empty());
        model.set_paused("s:1", false, now + Duration::from_secs(60));
        assert!(model.expire(now + Duration::from_millis(60500)).is_empty());
        assert_eq!(model.expire(now + Duration::from_secs(61)).len(), 1);
    }

    #[test]
    fn do_not_disturb_hides_toasts_and_new_ones_go_straight_to_history() {
        let now = Instant::now();
        let mut model = Model::new("s");
        model.received(incoming(1, "Hi"), 0, now);
        assert_eq!(
            model.set_do_not_disturb(true),
            vec![Change::Archived("s:1".into())]
        );
        model.received(incoming(2, "Again"), 1, now);
        assert!(model.toasts().is_empty());
        assert_eq!(model.entries.len(), 2);
        assert!(model.set_do_not_disturb(false).is_empty());
        assert!(
            model.toasts().is_empty(),
            "turning it off shows nothing again"
        );
    }

    #[test]
    fn a_replaced_notification_keeps_its_key_and_time_and_shows_again() {
        let now = Instant::now();
        let mut model = Model::new("s");
        model.received(incoming(1, "One"), 100, now);
        model.archive("s:1");
        model.received(incoming(1, "Two"), 900, now);
        assert_eq!(model.entries.len(), 1);
        assert_eq!(model.entries[0].received_ms, 100);
        assert_eq!(model.entries[0].summary, "Two");
        assert!(model.entries[0].toast);
    }

    #[test]
    fn any_close_but_an_expiry_removes_and_an_expiry_keeps_without_buttons() {
        let now = Instant::now();
        let mut model = Model::new("s");
        let mut with_action = incoming(1, "Mail");
        with_action.actions = vec![Action {
            key: "reply".into(),
            label: "Reply".into(),
        }];
        model.received(with_action, 0, now);
        model.received(incoming(2, "Other"), 1, now);
        assert_eq!(model.entries[1].actions.len(), 1);
        model.closed(1, true);
        assert!(
            model
                .get("s:1")
                .is_some_and(|e| e.actions.is_empty() && !e.open)
        );
        assert_eq!(model.closed(2, false), vec![Change::Removed("s:2".into())]);
    }

    #[test]
    fn actions_split_into_a_default_and_at_most_eight_buttons() {
        let mut actions = vec![Action {
            key: "default".into(),
            label: "Open".into(),
        }];
        actions.extend((0..12).map(|n| Action {
            key: format!("a{n}"),
            label: format!("A{n}"),
        }));
        let (default, buttons) = project_actions(&actions);
        assert!(default);
        assert_eq!(buttons.len(), 8);
    }

    #[test]
    fn groups_follow_the_newest_card_and_the_desktop_entry() {
        let now = Instant::now();
        let mut model = Model::new("s");
        model.received(incoming(1, "a"), 0, now);
        let mut other = incoming(2, "b");
        other.app_name = "Mail".into();
        model.received(other, 1, now);
        model.received(incoming(3, "c"), 2, now);
        let groups = model.groups();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].0, "Files");
        assert_eq!(groups[0].1.len(), 2);
    }

    #[test]
    fn text_is_cleaned_and_cut() {
        assert_eq!(bounded("a\u{0}b\n c ", 10), "a b  c");
        assert_eq!(bounded("abcdefghij", 8), "abcde...");
    }

    #[test]
    fn history_round_trips_and_a_bad_file_holds_nothing() {
        let now = Instant::now();
        let mut model = Model::new("s");
        model.received(incoming(1, "Hi"), 5, now);
        let text = encode(&model.saved());
        let mut again = Model::new("t");
        again.restore(decode(&text));
        assert_eq!(again.entries.len(), 1);
        assert!(again.entries[0].actions.is_empty() && !again.entries[0].toast);
        assert!(decode("{not json").is_empty());
    }

    #[test]
    fn screenshots_get_a_wide_picture() {
        assert!(large_image("Screenshot", "", ""));
        assert!(large_image("x", "Screen recording saved", ""));
        assert!(large_image("x", "y", "org.kde.spectacle"));
        assert!(!large_image("Mail", "Hi", "mail"));
    }

    #[test]
    fn a_notification_that_arrives_while_the_user_is_away_stays_and_so_does_its_update() {
        let now = Instant::now();
        let mut model = Model::new("s");
        model.set_away(true);
        model.received(incoming(1, "Hi"), 0, now);
        assert!(model.entries[0].persistent && model.entries[0].timeout.is_none());
        assert!(model.expire(now + Duration::from_secs(600)).is_empty());
        assert_eq!(model.entries[0].elapsed(now), None, "no ring");
        model.set_away(false);
        model.received(incoming(1, "Hi again"), 0, now);
        assert!(
            model.entries[0].persistent,
            "the update keeps what the first one was"
        );
        model.received(incoming(2, "New"), 0, now);
        assert!(!model.get("s:2").is_some_and(|e| e.persistent));
    }

    #[test]
    fn a_sender_that_asks_for_no_timeout_stays() {
        let now = Instant::now();
        let mut model = Model::new("s");
        let mut stays = incoming(1, "Hi");
        stays.expire_ms = 0;
        model.received(stays, 0, now);
        assert!(model.entries[0].persistent);
        assert!(model.expire(now + Duration::from_secs(600)).is_empty());
    }
}
