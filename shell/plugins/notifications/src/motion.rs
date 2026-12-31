//! Where a toast's node is drawn while a motion plays on it.
//!
//! The compositor plays a timed write on its own clock and keeps the target as the node's value, so what a plugin reads back
//! from the node is where the motion ends, not where the card is. The hub starts every motion on a toast, so it can say where the
//! card is drawn at any moment: that is what a press on a card that is still sliding in (or out) starts from, so that the card
//! stops where the pointer found it and goes on from there, with no jump.

use std::time::{Duration, Instant};

use bingux_shell_host::Curve;

/// One motion asked of the compositor on one number: from where it was, to `to`, over `seconds`, along `curve`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Track {
    pub from: f64,
    pub to: f64,
    pub start: Instant,
    pub seconds: f64,
    pub curve: Curve,
}

impl Track {
    /// Where the number is `at` the instant given: the curve's value over the time since the start, exact at both ends.
    pub fn value(&self, at: Instant) -> f64 {
        let elapsed = at.saturating_duration_since(self.start).as_secs_f64();
        if self.seconds <= 0.0 {
            return self.to;
        }
        let eased = self.curve.value(elapsed / self.seconds);
        self.from + (self.to - self.from) * eased
    }

    /// When the motion has reached `to`.
    pub fn ends(&self) -> Instant {
        self.start + Duration::from_secs_f64(self.seconds.max(0.0))
    }
}

/// A number the hub writes on a node, and what it knows of where the compositor draws it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown {
    /// Where it is when no motion plays: the last plain write, or where the last motion ended.
    rest: f64,
    track: Option<Track>,
}

impl Shown {
    pub fn new(at: f64) -> Self {
        Self {
            rest: at,
            track: None,
        }
    }

    /// Where the number is drawn at `now`.
    pub fn at(&self, now: Instant) -> f64 {
        match &self.track {
            Some(track) if now < track.ends() => track.value(now),
            Some(track) => track.to,
            None => self.rest,
        }
    }

    /// Where it ends up: the end of the motion that plays, or where it rests.
    pub fn target(&self) -> f64 {
        self.track.map_or(self.rest, |track| track.to)
    }

    /// Whether a motion is still playing at `now`.
    pub fn playing(&self, now: Instant) -> bool {
        self.track.is_some_and(|track| now < track.ends())
    }

    /// A plain write: the number is `value` at once, and no motion plays on it any more.
    pub fn put(&mut self, value: f64) {
        self.rest = value;
        self.track = None;
    }

    /// A motion the host starts at `start` from `from`: the entrance, which the host plays with the card's first picture.
    pub fn started(&mut self, from: f64, to: f64, start: Instant, seconds: f64, curve: Curve) {
        self.track = Some(Track {
            from,
            to,
            start,
            seconds,
            curve,
        });
    }

    /// A timed write from where the number is drawn now (the compositor continues a motion that plays from the value it has).
    pub fn play(&mut self, to: f64, now: Instant, seconds: f64, curve: Curve) {
        let from = self.at(now);
        self.started(from, to, now, seconds, curve);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    #[test]
    fn a_motion_follows_its_curve_and_ends_exactly_on_its_target() {
        let t0 = Instant::now();
        let mut x = Shown::new(396.0);
        x.started(396.0, 0.0, t0, 0.42, Curve::OutCubic);
        assert_eq!(x.at(t0), 396.0);
        let half = 396.0 * (1.0 - Curve::OutCubic.value(0.5));
        assert!((x.at(ms(t0, 210)) - half).abs() < 1e-9);
        assert_eq!(x.at(ms(t0, 420)), 0.0);
        assert_eq!(x.at(ms(t0, 2000)), 0.0);
        assert!(x.playing(ms(t0, 100)));
        assert!(!x.playing(ms(t0, 420)));
    }

    #[test]
    fn a_new_motion_starts_from_where_the_old_one_has_got_to() {
        let t0 = Instant::now();
        let mut x = Shown::new(0.0);
        x.started(0.0, 396.0, t0, 0.42, Curve::OutCubic);
        let there = x.at(ms(t0, 100));
        x.play(0.0, ms(t0, 100), 0.42, Curve::OutCubic);
        assert!((x.at(ms(t0, 100)) - there).abs() < 1e-9, "no jump");
        assert_eq!(x.at(ms(t0, 600)), 0.0);
    }

    #[test]
    fn a_plain_write_ends_the_motion_where_it_is_written() {
        let t0 = Instant::now();
        let mut x = Shown::new(0.0);
        x.started(0.0, 396.0, t0, 0.42, Curve::OutCubic);
        x.put(123.0);
        assert_eq!(x.at(ms(t0, 50)), 123.0);
        assert!(!x.playing(ms(t0, 50)));
        assert_eq!(x.target(), 123.0);
    }
}
