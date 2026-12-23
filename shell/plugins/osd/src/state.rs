//! What the OSD has to show, and until when: `OsdState.qml` without its socket.
//!
//! A [`Record`] says what to show (an icon, a label, a level) and on which outputs. [`State::show`] keeps it for
//! [`HOLD`], and a newer record for the same monitor replaces the older and restarts the clock. A surface asks
//! [`State::request_for`] by connector name, never by index, so an output that is unplugged or renamed neither keeps nor
//! loses a card it is not listed on.
//!
//! The state holds no timer: a record carries the instant it expires, and the surface that shows it wakes itself for that
//! instant ([`State::next_expiry`]).

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use bingux_ui::desktop::OsdReading;

/// How long a record is shown (`OsdState.qml:15`), counted from the moment it was read, not the moment of the event.
pub const HOLD: Duration = Duration::from_millis(1500);

/// The outputs a record is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Targets {
    /// Every output there is: what the volume keys mean, as the QML's producer sends one record per monitor.
    All,
    /// The outputs with these connector names (`HDMI-A-1`), whether they are connected now or not.
    Named(Vec<String>),
}

impl Targets {
    /// Whether the output called `connector` is one of them.
    pub fn includes(&self, connector: &str) -> bool {
        match self {
            Targets::All => true,
            Targets::Named(names) => {
                !connector.is_empty() && names.iter().any(|name| name == connector)
            }
        }
    }
}

/// One thing to show.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    /// The monitor it is for: a record replaces the one before it with the same monitor.
    pub monitor: u32,
    /// The outputs it appears on.
    pub targets: Targets,
    /// What the card says.
    pub reading: OsdReading,
}

/// A record being shown.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    /// What it is for.
    pub record: Record,
    /// When it stops being shown.
    pub expires: Instant,
}

/// The records on show, by monitor.
#[derive(Debug, Default)]
pub struct State {
    requests: BTreeMap<u32, Request>,
    /// How many records were shown: a card that sees this change knows it has something new.
    serial: u64,
}

impl State {
    /// No records.
    pub fn new() -> Self {
        Self::default()
    }

    /// Shows `record` from `now`, replacing the record of its monitor.
    pub fn show(&mut self, record: Record, now: Instant) {
        self.serial += 1;
        self.requests.insert(
            record.monitor,
            Request {
                record,
                expires: now + HOLD,
            },
        );
    }

    /// Restarts the clock of the records that name `connector`, from `now`: they are not on show while the card that would show them
    /// cannot be drawn (its fonts are still being made, its icon is not rasterised yet), so they must not age. Nothing is shortened.
    pub fn postpone(&mut self, connector: &str, now: Instant) {
        for request in self.requests.values_mut() {
            if request.record.targets.includes(connector) {
                request.expires = request.expires.max(now + HOLD);
            }
        }
    }

    /// How many records were shown so far.
    pub fn serial(&self) -> u64 {
        self.serial
    }

    /// The record the output called `connector` shows at `now`: the first, by monitor, that has not expired and names it
    /// (`requestForOutputName`).
    pub fn request_for(&self, connector: &str, now: Instant) -> Option<&Request> {
        self.requests
            .values()
            .find(|request| request.expires > now && request.record.targets.includes(connector))
    }

    /// Forgets the records that expired by `now`.
    pub fn sweep(&mut self, now: Instant) {
        self.requests.retain(|_, request| request.expires > now);
    }

    /// When the first record still on show expires.
    pub fn next_expiry(&self) -> Option<Instant> {
        self.requests.values().map(|request| request.expires).min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(monitor: u32, targets: Targets, level: f64) -> Record {
        Record {
            monitor,
            targets,
            reading: OsdReading::new("audio-volume-high-symbolic", "Speakers", level, 1.0),
        }
    }

    #[test]
    fn a_record_is_shown_for_a_second_and_a_half() {
        let mut state = State::new();
        let start = Instant::now();
        state.show(record(0, Targets::All, 0.5), start);
        assert!(state.request_for("DP-1", start).is_some());
        assert!(
            state
                .request_for("DP-1", start + Duration::from_millis(1499))
                .is_some()
        );
        assert!(
            state
                .request_for("DP-1", start + Duration::from_millis(1500))
                .is_none()
        );
        assert_eq!(state.next_expiry(), Some(start + HOLD));
        state.sweep(start + HOLD);
        assert_eq!(state.next_expiry(), None);
    }

    #[test]
    fn a_record_does_not_age_while_its_card_cannot_be_drawn() {
        let mut state = State::new();
        let start = Instant::now();
        state.show(record(0, Targets::Named(vec!["DP-1".into()]), 0.5), start);
        state.show(
            record(1, Targets::Named(vec!["HDMI-A-1".into()]), 0.3),
            start,
        );
        // The card of DP-1 waits for its fonts for ten seconds, asking again whenever its clock would have run out.
        let mut now = start;
        let mut last = start;
        while now < start + Duration::from_secs(10) {
            state.postpone("DP-1", now);
            assert!(state.request_for("DP-1", now).is_some(), "still on show");
            last = now;
            now += Duration::from_millis(1400);
        }
        // Then it is drawn, and the record has its whole time from the last moment it waited.
        assert!(
            state
                .request_for("DP-1", last + Duration::from_millis(1499))
                .is_some()
        );
        assert!(state.request_for("DP-1", last + HOLD).is_none());
        // A record for another output is not held by it.
        assert!(
            state
                .request_for("HDMI-A-1", start + Duration::from_millis(1499))
                .is_some()
        );
        assert!(state.request_for("HDMI-A-1", start + HOLD).is_none());
    }

    #[test]
    fn a_newer_record_for_the_monitor_replaces_the_older_and_restarts_the_clock() {
        let mut state = State::new();
        let start = Instant::now();
        state.show(record(0, Targets::All, 0.2), start);
        let later = start + Duration::from_millis(1000);
        state.show(record(0, Targets::All, 0.4), later);
        let shown = state.request_for("DP-1", later).expect("shown");
        assert_eq!(shown.record.reading.level, 0.4);
        assert_eq!(shown.expires, later + HOLD);
        assert_eq!(state.serial(), 2);
    }

    #[test]
    fn a_record_names_its_outputs_by_connector() {
        let mut state = State::new();
        let now = Instant::now();
        state.show(record(1, Targets::Named(vec!["HDMI-A-1".into()]), 0.3), now);
        assert!(state.request_for("HDMI-A-1", now).is_some());
        assert!(state.request_for("DP-1", now).is_none());
        assert!(
            state.request_for("", now).is_none(),
            "an output with no name is on no list"
        );
    }

    #[test]
    fn the_first_monitor_wins_where_two_records_name_one_output() {
        let mut state = State::new();
        let now = Instant::now();
        state.show(record(2, Targets::All, 0.9), now);
        state.show(record(1, Targets::All, 0.1), now);
        let shown = state.request_for("DP-1", now).expect("shown");
        assert_eq!(shown.record.reading.level, 0.1);
    }

    #[test]
    fn an_all_record_is_shown_on_an_output_with_no_name() {
        let mut state = State::new();
        let now = Instant::now();
        state.show(record(0, Targets::All, 0.5), now);
        assert!(state.request_for("", now).is_some());
    }
}
