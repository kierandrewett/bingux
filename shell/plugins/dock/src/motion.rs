//! A number that moves along a curve, as a QML `Behavior` moves a property: a new target starts from where the number is now.
//!
//! The dock's motion inside its surface (a tile sliding aside for a drag, a tile coming in, the lift of a dragged icon) is sampled
//! from these on the plugin's clock, so a test with a made-up clock sees exactly the frames a person would. Motion of a whole node
//! (a card appearing) is the host's.

use std::time::{Duration, Instant};

use bingux_shell_host::Curve;

/// A number that is at rest or on its way to a target.
#[derive(Clone, Copy, Debug)]
pub struct Animated {
    from: f64,
    to: f64,
    started: Instant,
    duration: Duration,
    curve: Curve,
}

impl Animated {
    /// At rest at `value`.
    pub fn at(value: f64, now: Instant) -> Self {
        Self {
            from: value,
            to: value,
            started: now,
            duration: Duration::ZERO,
            curve: Curve::Linear,
        }
    }

    /// Where the number is at `now`.
    pub fn value(&self, now: Instant) -> f64 {
        if self.duration.is_zero() {
            return self.to;
        }
        let elapsed = now.saturating_duration_since(self.started);
        if elapsed >= self.duration {
            return self.to;
        }
        let progress = elapsed.as_secs_f64() / self.duration.as_secs_f64();
        self.from + (self.to - self.from) * self.curve.value(progress)
    }

    /// Where it is going.
    pub fn target(&self) -> f64 {
        self.to
    }

    /// Whether it is still on its way at `now`.
    pub fn running(&self, now: Instant) -> bool {
        !self.duration.is_zero() && now.saturating_duration_since(self.started) < self.duration
    }

    /// Goes to `to` along `curve` in `ms`, starting from where it is at `now`. The same target again leaves a motion on its way
    /// alone; `ms` of 0 (reduced motion) lands at once.
    pub fn go(&mut self, now: Instant, to: f64, ms: u64, curve: Curve) {
        if (self.to - to).abs() < f64::EPSILON {
            return;
        }
        let here = self.value(now);
        if ms == 0 {
            *self = Self::at(to, now);
            return;
        }
        *self = Self {
            from: here,
            to,
            started: now,
            duration: Duration::from_millis(ms),
            curve,
        };
    }

    /// Starts from `from` (not from where it is) and goes to `to`.
    pub fn go_from(&mut self, now: Instant, from: f64, to: f64, ms: u64, curve: Curve) {
        *self = Self::at(from, now);
        if ms == 0 {
            self.to = to;
            self.from = to;
        } else {
            self.go(now, to, ms, curve);
        }
    }

    /// Puts it at `value` with no motion.
    pub fn set(&mut self, now: Instant, value: f64) {
        *self = Self::at(value, now);
    }

    /// When it arrives, if it is on its way.
    pub fn ends(&self) -> Option<Instant> {
        (!self.duration.is_zero()).then(|| self.started + self.duration)
    }
}

/// The earlier of two optional instants.
pub fn sooner(a: Option<Instant>, b: Option<Instant>) -> Option<Instant> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_at_rest_stays_and_a_target_moves_it_along_the_curve() {
        let start = Instant::now();
        let mut number = Animated::at(0.0, start);
        assert!(!number.running(start));
        number.go(start, 1.0, 100, Curve::OutCubic);
        assert!(number.running(start));
        assert_eq!(number.value(start), 0.0);
        let half = number.value(start + Duration::from_millis(50));
        // Out cubic is 0.875 at the half.
        assert!((half - 0.875).abs() < 1e-9, "{half}");
        assert_eq!(number.value(start + Duration::from_millis(100)), 1.0);
        assert!(!number.running(start + Duration::from_millis(100)));
    }

    #[test]
    fn a_new_target_starts_from_where_the_number_is() {
        let start = Instant::now();
        let mut number = Animated::at(0.0, start);
        number.go(start, 1.0, 100, Curve::Linear);
        let mid = start + Duration::from_millis(50);
        number.go(mid, 0.0, 100, Curve::Linear);
        assert!((number.value(mid) - 0.5).abs() < 1e-9);
        assert!((number.value(mid + Duration::from_millis(50)) - 0.25).abs() < 1e-9);
    }

    #[test]
    fn the_same_target_does_not_restart_a_motion_and_zero_milliseconds_lands_at_once() {
        let start = Instant::now();
        let mut number = Animated::at(0.0, start);
        number.go(start, 1.0, 100, Curve::Linear);
        number.go(start + Duration::from_millis(60), 1.0, 100, Curve::Linear);
        assert_eq!(number.ends(), Some(start + Duration::from_millis(100)));
        number.go(start, 5.0, 0, Curve::Linear);
        assert_eq!(number.value(start), 5.0);
        assert!(!number.running(start));
    }

    #[test]
    fn a_motion_can_start_from_a_given_value() {
        let start = Instant::now();
        let mut number = Animated::at(7.0, start);
        number.go_from(start, 0.0, 1.0, 100, Curve::Linear);
        assert_eq!(number.value(start), 0.0);
        assert!((number.value(start + Duration::from_millis(25)) - 0.25).abs() < 1e-9);
    }
}
