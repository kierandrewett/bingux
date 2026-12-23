//! When the dock's tooltip shows and goes (`Dock.qml:674-706, 2229-2236, 2352-2358`, `Theme.qml:181-198`).
//!
//! The pointer resting on a tile for 500 ms shows its tooltip. While a tooltip is up, and for a second after one goes, the next one
//! shows at once, so moving along the dock keeps the bubble. Leaving a tile hides it after 120 ms unless another tile is entered
//! first; a press hides it at once. Nothing shows while a menu is open or a tile is dragged.

use std::time::{Duration, Instant};

/// How long the pointer rests before a tooltip shows (`Theme.tooltipDelay`).
pub const DELAY: Duration = Duration::from_millis(500);
/// How long after a tooltip goes the next one shows at once (`tooltipCooldown`).
pub const COOLDOWN: Duration = Duration::from_millis(1000);
/// How long a tooltip waits to go once the pointer has left its tile (`tooltipHideDelay`).
pub const HIDE_DELAY: Duration = Duration::from_millis(120);

/// What the card of the tooltip has to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// Show the bubble over `tile` with `text`.
    Show { tile: String },
    /// It is up and moves to another tile.
    Move { tile: String },
    /// It fades out.
    Hide,
}

/// The tooltip's timers and what it shows.
#[derive(Clone, Debug, Default)]
pub struct Tips {
    /// The tile whose tooltip is up, or the tile the pointer is on while one is.
    owner: Option<String>,
    shown: bool,
    /// The tile whose tooltip waits for its delay, and when it is due.
    pending: Option<(String, Instant)>,
    /// When a tooltip that is up and unowned goes.
    hide_at: Option<Instant>,
    /// Until when a tooltip that went still counts as recent.
    cooled: Option<Instant>,
}

impl Tips {
    pub fn is_shown(&self) -> bool {
        self.shown
    }

    /// The tile the tooltip is on.
    pub fn tile(&self) -> Option<&str> {
        self.shown.then_some(self.owner.as_deref()).flatten()
    }

    fn warm(&self, now: Instant) -> bool {
        self.shown || self.cooled.is_some_and(|until| now < until)
    }

    /// The pointer came onto a tile. `allowed` is false while the tile is entering, a menu is open or a drag runs.
    pub fn enter(&mut self, tile: &str, allowed: bool, now: Instant) {
        self.hide_at = None;
        self.pending = None;
        if allowed {
            let delay = if self.warm(now) {
                Duration::ZERO
            } else {
                DELAY
            };
            self.pending = Some((tile.to_owned(), now + delay));
        }
    }

    /// The pointer left a tile.
    pub fn leave(&mut self, tile: &str, now: Instant) {
        if self
            .pending
            .as_ref()
            .is_some_and(|(pending, _)| pending == tile)
        {
            self.pending = None;
        }
        if self.owner.as_deref() == Some(tile) {
            self.owner = None;
            self.hide_at = Some(now + HIDE_DELAY);
        }
    }

    /// A press, a drag, a menu: the tooltip goes now.
    pub fn dismiss(&mut self, now: Instant) -> Vec<Change> {
        self.hide_at = None;
        self.pending = None;
        self.owner = None;
        self.hide(now)
    }

    fn hide(&mut self, now: Instant) -> Vec<Change> {
        if !self.shown {
            return Vec::new();
        }
        self.shown = false;
        self.cooled = Some(now + COOLDOWN);
        vec![Change::Hide]
    }

    /// Runs the timers due at `now`. `allowed` says whether the tile that waits may show its tooltip now (the tile's menu is not
    /// open and nothing is dragged).
    pub fn tick(&mut self, now: Instant, allowed: &dyn Fn(&str) -> bool) -> Vec<Change> {
        let mut changes = Vec::new();
        if let Some((tile, due)) = self.pending.clone()
            && due <= now
        {
            self.pending = None;
            if allowed(&tile) {
                let moved = self.shown;
                self.owner = Some(tile.clone());
                self.hide_at = None;
                self.shown = true;
                changes.push(if moved {
                    Change::Move { tile }
                } else {
                    Change::Show { tile }
                });
            }
        }
        if let Some(at) = self.hide_at
            && at <= now
        {
            self.hide_at = None;
            if self.owner.is_none() {
                changes.extend(self.hide(now));
            }
        }
        changes
    }

    /// When a timer is next due.
    pub fn next_wake(&self) -> Option<Instant> {
        let pending = self.pending.as_ref().map(|(_, due)| *due);
        match (pending, self.hide_at) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn yes(_: &str) -> bool {
        true
    }

    fn after(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    #[test]
    fn a_tooltip_shows_after_500_ms_of_rest_and_not_before() {
        let start = Instant::now();
        let mut tips = Tips::default();
        tips.enter("a", true, start);
        assert!(tips.tick(after(start, 499), &yes).is_empty());
        assert_eq!(
            tips.tick(after(start, 500), &yes),
            [Change::Show { tile: "a".into() }]
        );
        assert_eq!(tips.tile(), Some("a"));
    }

    #[test]
    fn moving_to_the_next_tile_while_one_is_up_shows_the_next_at_once_and_keeps_the_bubble() {
        let start = Instant::now();
        let mut tips = Tips::default();
        tips.enter("a", true, start);
        tips.tick(after(start, 500), &yes);
        tips.leave("a", after(start, 600));
        tips.enter("b", true, after(start, 610));
        assert_eq!(
            tips.tick(after(start, 610), &yes),
            [Change::Move { tile: "b".into() }]
        );
        // The hide timer of the first tile was cancelled by the second.
        assert!(tips.tick(after(start, 1000), &yes).is_empty());
        assert!(tips.is_shown());
    }

    #[test]
    fn leaving_hides_after_120_ms_and_the_next_tooltip_within_a_second_is_warm() {
        let start = Instant::now();
        let mut tips = Tips::default();
        tips.enter("a", true, start);
        tips.tick(after(start, 500), &yes);
        tips.leave("a", after(start, 700));
        assert!(tips.tick(after(start, 819), &yes).is_empty());
        assert_eq!(tips.tick(after(start, 820), &yes), [Change::Hide]);
        // 900 ms after it went: still warm.
        tips.enter("b", true, after(start, 1720));
        assert_eq!(tips.next_wake(), Some(after(start, 1720)));
        // 1 s after it went, cold again.
        let mut cold = Tips::default();
        cold.enter("a", true, start);
        cold.tick(after(start, 500), &yes);
        cold.leave("a", after(start, 700));
        cold.tick(after(start, 820), &yes);
        cold.enter("b", true, after(start, 1821));
        assert_eq!(cold.next_wake(), Some(after(start, 2321)));
    }

    #[test]
    fn a_press_hides_at_once_and_a_tile_that_may_not_show_does_not() {
        let start = Instant::now();
        let mut tips = Tips::default();
        tips.enter("a", true, start);
        tips.tick(after(start, 500), &yes);
        assert_eq!(tips.dismiss(after(start, 600)), [Change::Hide]);
        assert!(!tips.is_shown());
        assert!(tips.dismiss(after(start, 601)).is_empty());
        tips.enter("b", true, after(start, 602));
        let no = |_: &str| false;
        assert!(tips.tick(after(start, 602), &no).is_empty());
        assert!(!tips.is_shown());
        // A tile that may not show starts nothing.
        let mut tips = Tips::default();
        tips.enter("a", false, start);
        assert_eq!(tips.next_wake(), None);
    }

    #[test]
    fn leaving_before_the_delay_shows_nothing() {
        let start = Instant::now();
        let mut tips = Tips::default();
        tips.enter("a", true, start);
        tips.leave("a", after(start, 300));
        assert!(tips.tick(after(start, 600), &yes).is_empty());
    }
}
