//! When a tooltip shows (`BarTooltip.qml`, `Theme.tooltipDelay`): a state machine with no clock of its own. The top bar and the
//! sidebar share it; a source is whatever a surface calls the control a tooltip hangs from.
//!
//! A tooltip is asked for when the pointer comes to a control and withdrawn when it leaves. It shows after 500 ms of rest, or at
//! once when the shell is warm: a tooltip is up, or one went less than a second ago. A control that is asked for while another's
//! tooltip is up takes it over without a pause, and a tooltip whose text changes while it is up shows the new text.

use std::time::{Duration, Instant};

use bingux_ui::desktop::AnchorRect;

use crate::ui::Tip;

/// How long the pointer rests before a tooltip shows when none is warm (`Theme.tooltipDelay`).
pub const DELAY: Duration = Duration::from_millis(500);
/// How long after one hides the next shows at once (`Theme.tooltipCooldown`).
pub const WARM: Duration = Duration::from_millis(1000);

/// What the plugin is to do with the tooltip window.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// Show `tip` under `anchor`.
    Show { anchor: AnchorRect, tip: Tip },
    /// The tooltip on show says something else or hangs from another place now.
    Update { anchor: AnchorRect, tip: Tip },
    /// Fade the tooltip out.
    Hide,
}

#[derive(Clone, Debug, PartialEq)]
struct Wanted<Source> {
    source: Source,
    anchor: AnchorRect,
    tip: Tip,
}

/// The tooltip's life.
#[derive(Debug)]
pub struct Tips<Source> {
    wanted: Option<Wanted<Source>>,
    /// What is on show, if anything.
    shown: Option<Wanted<Source>>,
    /// When the wanted tooltip is due.
    due: Option<Instant>,
    /// When the last tooltip went.
    hidden_at: Option<Instant>,
    /// When the tooltip on show goes by itself (its tip's timeout), if it has one.
    expires: Option<Instant>,
}

impl<Source> Default for Tips<Source> {
    fn default() -> Self {
        Self {
            wanted: None,
            shown: None,
            due: None,
            hidden_at: None,
            expires: None,
        }
    }
}

impl<Source: Clone + PartialEq> Tips<Source> {
    pub fn new() -> Self {
        Self::default()
    }

    fn warm(&self, now: Instant) -> bool {
        self.shown.is_some()
            || self
                .hidden_at
                .is_some_and(|at| now.duration_since(at) < WARM)
    }

    /// The pointer came to `source`'s control, or its tooltip's words changed.
    pub fn request(
        &mut self,
        source: Source,
        anchor: AnchorRect,
        tip: Tip,
        now: Instant,
    ) -> Vec<Change> {
        let wanted = Wanted {
            source,
            anchor,
            tip,
        };
        if self.wanted.as_ref() == Some(&wanted) {
            return Vec::new();
        }
        let delay = if self.warm(now) {
            Duration::ZERO
        } else {
            DELAY
        };
        self.wanted = Some(wanted);
        self.due = Some(now + delay);
        self.tick(now)
    }

    /// The pointer left `source`'s control (or its tooltip is no longer wanted).
    pub fn release(&mut self, source: Source, now: Instant) -> Vec<Change> {
        if self
            .wanted
            .as_ref()
            .is_none_or(|wanted| wanted.source != source)
        {
            return Vec::new();
        }
        self.wanted = None;
        self.due = None;
        self.expires = None;
        if self.shown.take().is_some() {
            self.hidden_at = Some(now);
            vec![Change::Hide]
        } else {
            Vec::new()
        }
    }

    /// Hides whatever is up or pending, as a popup that opens does (a metrics tooltip is suppressed while its popup is).
    pub fn clear(&mut self, now: Instant) -> Vec<Change> {
        let source = self.wanted.as_ref().map(|wanted| wanted.source.clone());
        match source {
            Some(source) => self.release(source, now),
            None => Vec::new(),
        }
    }

    /// Time passed: shows the tooltip that is due, and takes down the one whose time is up.
    pub fn tick(&mut self, now: Instant) -> Vec<Change> {
        if self.expires.is_some_and(|at| at <= now) {
            // The tooltip stays wanted, so the same hover does not bring it back.
            self.expires = None;
            if self.shown.take().is_some() {
                self.hidden_at = Some(now);
                return vec![Change::Hide];
            }
        }
        let Some(due) = self.due else {
            return Vec::new();
        };
        if due > now {
            return Vec::new();
        }
        self.due = None;
        let Some(wanted) = self.wanted.clone() else {
            return Vec::new();
        };
        if wanted.tip.text.is_empty() {
            return Vec::new();
        }
        let change = if self.shown.is_some() {
            Change::Update {
                anchor: wanted.anchor,
                tip: wanted.tip.clone(),
            }
        } else {
            Change::Show {
                anchor: wanted.anchor,
                tip: wanted.tip.clone(),
            }
        };
        self.expires = wanted.tip.timeout.map(|timeout| now + timeout);
        self.shown = Some(wanted);
        vec![change]
    }

    /// When to call [`tick`](Self::tick) next.
    pub fn next_wake(&self) -> Option<Instant> {
        match (self.due, self.expires) {
            (Some(due), Some(expires)) => Some(due.min(expires)),
            (due, expires) => due.or(expires),
        }
    }

    /// The control whose tooltip is wanted now: the pointer is on it and nothing has withdrawn the tooltip.
    pub fn wanted_source(&self) -> Option<Source> {
        self.wanted.as_ref().map(|wanted| wanted.source.clone())
    }

    /// Whether a tooltip is on show.
    pub fn is_shown(&self) -> bool {
        self.shown.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sources the tests name the controls by.
    #[derive(Clone, Debug, PartialEq)]
    enum Source {
        Bell,
        Keyboard,
        Metrics,
        Row(String),
    }

    fn anchor(x: f32) -> AnchorRect {
        AnchorRect {
            x,
            y: 0.0,
            width: 48.0,
            height: 32.0,
        }
    }

    #[test]
    fn a_tooltip_with_a_timeout_goes_by_itself_and_the_same_hover_does_not_bring_it_back() {
        let start = Instant::now();
        let mut tips = Tips::new();
        let tip = Tip::new("row").timeout(Some(Duration::from_secs(8)));
        tips.request(Source::Row("a".into()), anchor(0.0), tip.clone(), start);
        let shown = tips.tick(start + DELAY);
        assert!(matches!(shown.as_slice(), [Change::Show { .. }]));
        assert_eq!(
            tips.next_wake(),
            Some(start + DELAY + Duration::from_secs(8))
        );
        assert_eq!(
            tips.tick(start + DELAY + Duration::from_secs(8)),
            [Change::Hide]
        );
        assert!(!tips.is_shown());
        let again = tips.request(
            Source::Row("a".into()),
            anchor(0.0),
            tip,
            start + Duration::from_secs(20),
        );
        assert!(again.is_empty(), "still the same hover");
    }

    #[test]
    fn a_tooltip_waits_half_a_second_when_the_shell_is_cold() {
        let start = Instant::now();
        let mut tips = Tips::new();
        assert!(
            tips.request(Source::Bell, anchor(0.0), Tip::new("Notifications"), start)
                .is_empty()
        );
        assert_eq!(tips.next_wake(), Some(start + DELAY));
        assert!(tips.tick(start + Duration::from_millis(499)).is_empty());
        let shown = tips.tick(start + DELAY);
        assert!(matches!(shown.as_slice(), [Change::Show { .. }]));
        assert!(tips.is_shown());
    }

    #[test]
    fn leaving_before_the_delay_shows_nothing() {
        let start = Instant::now();
        let mut tips = Tips::new();
        tips.request(Source::Bell, anchor(0.0), Tip::new("Notifications"), start);
        assert!(
            tips.release(Source::Bell, start + Duration::from_millis(100))
                .is_empty()
        );
        assert!(tips.tick(start + Duration::from_secs(2)).is_empty());
    }

    #[test]
    fn a_tooltip_that_went_less_than_a_second_ago_leaves_the_next_one_no_wait() {
        let start = Instant::now();
        let mut tips = Tips::new();
        tips.request(Source::Bell, anchor(0.0), Tip::new("Notifications"), start);
        tips.tick(start + DELAY);
        let end = start + Duration::from_secs(2);
        assert_eq!(tips.release(Source::Bell, end), [Change::Hide]);
        let next = end + Duration::from_millis(900);
        let shown = tips.request(
            Source::Keyboard,
            anchor(100.0),
            Tip::new("English (US)"),
            next,
        );
        assert!(matches!(shown.as_slice(), [Change::Show { .. }]), "at once");
        // A second after it went, the shell is cold again.
        tips.release(Source::Keyboard, next);
        let cold = next + WARM;
        assert!(
            tips.request(Source::Bell, anchor(0.0), Tip::new("Notifications"), cold)
                .is_empty()
        );
    }

    #[test]
    fn moving_from_one_control_to_the_next_hands_the_tooltip_over() {
        let start = Instant::now();
        let mut tips = Tips::new();
        tips.request(
            Source::Metrics,
            anchor(0.0),
            Tip::new("System monitors"),
            start,
        );
        tips.tick(start + DELAY);
        let at = start + Duration::from_secs(1);
        let changes = tips.request(
            Source::Keyboard,
            anchor(100.0),
            Tip::new("English (US)"),
            at,
        );
        assert!(matches!(changes.as_slice(), [Change::Update { .. }]));
        // The first control's leave arrives after the second's enter: it must not hide the new one.
        assert!(tips.release(Source::Metrics, at).is_empty());
        assert!(tips.is_shown());
    }

    #[test]
    fn a_tooltip_with_new_words_updates_in_place() {
        let start = Instant::now();
        let mut tips = Tips::new();
        tips.request(
            Source::Bell,
            anchor(0.0),
            Tip::new("Notifications").supporting("0 unread notifications"),
            start,
        );
        tips.tick(start + DELAY);
        let changes = tips.request(
            Source::Bell,
            anchor(0.0),
            Tip::new("Notifications").supporting("1 unread notification"),
            start + Duration::from_secs(1),
        );
        assert!(matches!(changes.as_slice(), [Change::Update { .. }]));
        // The same words again change nothing.
        assert!(
            tips.request(
                Source::Bell,
                anchor(0.0),
                Tip::new("Notifications").supporting("1 unread notification"),
                start + Duration::from_secs(2)
            )
            .is_empty()
        );
    }

    #[test]
    fn the_control_that_is_wanted_is_named_until_it_is_released() {
        let start = Instant::now();
        let mut tips = Tips::new();
        assert_eq!(tips.wanted_source(), None);
        tips.request(Source::Bell, anchor(0.0), Tip::new("Notifications"), start);
        assert_eq!(tips.wanted_source(), Some(Source::Bell));
        tips.release(Source::Bell, start);
        assert_eq!(tips.wanted_source(), None);
    }

    #[test]
    fn a_popup_opening_clears_the_tooltip() {
        let start = Instant::now();
        let mut tips = Tips::new();
        tips.request(
            Source::Metrics,
            anchor(0.0),
            Tip::new("System monitors"),
            start,
        );
        tips.tick(start + DELAY);
        assert_eq!(tips.clear(start + Duration::from_secs(1)), [Change::Hide]);
        assert!(!tips.is_shown());
    }
}
