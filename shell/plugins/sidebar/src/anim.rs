//! Values that move over time, as the QML's `Behavior` and `NumberAnimation` move them.
//!
//! The sidebar steps these itself instead of asking the compositor to play them, because what they drive (the room the panel
//! reserves, what the bar, the dock and the toasts keep clear of) must follow the panel frame by frame, as it does in the QML.

use std::time::{Duration, Instant};

use bingux_shell_host::Curve;

/// A number going from where it was to where it is told to go, along a curve.
#[derive(Clone, Copy, Debug)]
pub struct Tween {
    from: f64,
    to: f64,
    start: Instant,
    duration: Duration,
    curve: Curve,
}

impl Tween {
    /// A number at rest at `value`.
    pub fn at(value: f64, now: Instant) -> Self {
        Self {
            from: value,
            to: value,
            start: now,
            duration: Duration::ZERO,
            curve: Curve::Linear,
        }
    }

    /// Where it is at `now`.
    pub fn value(&self, now: Instant) -> f64 {
        let span = self.duration.as_secs_f64();
        if span <= 0.0 {
            return self.to;
        }
        let elapsed = now.saturating_duration_since(self.start).as_secs_f64();
        if elapsed >= span {
            return self.to;
        }
        self.from + (self.to - self.from) * self.curve.value(elapsed / span)
    }

    /// Where it is going.
    pub fn target(&self) -> f64 {
        self.to
    }

    /// Whether it is still moving at `now`.
    pub fn running(&self, now: Instant) -> bool {
        self.duration > Duration::ZERO && now.saturating_duration_since(self.start) < self.duration
    }

    /// Sends it to `to` from where it is, over `duration` along `curve`. It starts again when it is sent where it is already
    /// going only if it was not going there: a `NumberAnimation` restarted on the same target is not restarted here.
    pub fn go(&mut self, to: f64, duration: Duration, curve: Curve, now: Instant) {
        if (to - self.to).abs() < f64::EPSILON && self.running(now) {
            return;
        }
        let from = self.value(now);
        if duration.is_zero() {
            self.set(to, now);
            return;
        }
        *self = Self {
            from,
            to,
            start: now,
            duration,
            curve,
        };
    }

    /// Puts it at `value` at once, ending any motion.
    pub fn set(&mut self, value: f64, now: Instant) {
        *self = Self::at(value, now);
    }

    /// When it needs the next frame: at once while it runs.
    pub fn due(&self, now: Instant) -> Option<Instant> {
        self.running(now).then_some(now)
    }
}

/// The hint pulse (`dragHint`, `:270-288`): two loops of up to 1 in 120 ms along out cubic then down to 0 in 260 ms along in-out
/// cubic. It tells the person a click is not enough and the pill has to be dragged.
#[derive(Clone, Copy, Debug)]
pub struct Pulse {
    start: Option<Instant>,
    reduced: bool,
}

/// One loop of the pulse: up, then down.
const UP: Duration = Duration::from_millis(120);
const DOWN: Duration = Duration::from_millis(260);
const LOOPS: u32 = 2;

impl Pulse {
    /// A pulse at rest.
    pub fn new(reduced: bool) -> Self {
        Self {
            start: None,
            reduced,
        }
    }

    /// Starts it again.
    pub fn restart(&mut self, now: Instant) {
        self.start = Some(now);
    }

    /// Stops it where it is (the value reads 0 from now on).
    pub fn stop(&mut self) {
        self.start = None;
    }

    /// Whether it runs at `now`. With reduced motion it runs for no time at all: its duration is 0 and it ends at once.
    pub fn running(&self, now: Instant) -> bool {
        self.start.is_some_and(|start| {
            !self.reduced && now.saturating_duration_since(start) < (UP + DOWN) * LOOPS
        })
    }

    /// `hintStrength` at `now`.
    pub fn value(&self, now: Instant) -> f64 {
        let Some(start) = self.start else {
            return 0.0;
        };
        if self.reduced {
            return 0.0;
        }
        let elapsed = now.saturating_duration_since(start);
        if elapsed >= (UP + DOWN) * LOOPS {
            return 0.0;
        }
        let in_loop = Duration::from_nanos((elapsed.as_nanos() % (UP + DOWN).as_nanos()) as u64);
        if in_loop < UP {
            Curve::OutCubic.value(in_loop.as_secs_f64() / UP.as_secs_f64())
        } else {
            1.0 - Curve::InOutCubic.value((in_loop - UP).as_secs_f64() / DOWN.as_secs_f64())
        }
    }

    /// Whether it ended since it was started and has not been collected: the QML restarts the dismiss timer from `onStopped`.
    pub fn finished(&self, now: Instant) -> bool {
        self.start.is_some() && !self.running(now)
    }

    /// Takes the finished state: afterwards it is at rest.
    pub fn collect(&mut self) {
        self.start = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: u64, base: Instant) -> Instant {
        base + Duration::from_millis(ms)
    }

    #[test]
    fn a_tween_runs_along_its_curve_and_stops_at_the_target() {
        let base = Instant::now();
        let mut reveal = Tween::at(0.0, base);
        reveal.go(1.0, Duration::from_millis(180), Curve::OutCubic, base);
        assert_eq!(reveal.value(base), 0.0);
        let half = reveal.value(at(90, base));
        assert!((half - Curve::OutCubic.value(0.5)).abs() < 1e-9);
        assert!(half > 0.5, "out cubic is ahead of linear");
        assert_eq!(reveal.value(at(180, base)), 1.0);
        assert!(reveal.running(at(179, base)));
        assert!(!reveal.running(at(180, base)));
    }

    #[test]
    fn a_tween_sent_back_starts_from_where_it_is() {
        let base = Instant::now();
        let mut reveal = Tween::at(0.0, base);
        reveal.go(1.0, Duration::from_millis(180), Curve::OutCubic, base);
        let part = reveal.value(at(60, base));
        reveal.go(
            0.0,
            Duration::from_millis(180),
            Curve::OutCubic,
            at(60, base),
        );
        assert_eq!(reveal.value(at(60, base)), part);
        assert_eq!(reveal.value(at(240, base)), 0.0);
    }

    #[test]
    fn a_tween_sent_where_it_is_already_going_is_not_restarted() {
        let base = Instant::now();
        let mut value = Tween::at(0.0, base);
        value.go(1.0, Duration::from_millis(160), Curve::OutCubic, base);
        let before = value.value(at(80, base));
        value.go(
            1.0,
            Duration::from_millis(160),
            Curve::OutCubic,
            at(80, base),
        );
        assert_eq!(value.value(at(80, base)), before);
        assert_eq!(value.value(at(160, base)), 1.0, "it still lands on time");
    }

    #[test]
    fn a_zero_duration_is_a_jump() {
        let base = Instant::now();
        let mut value = Tween::at(0.0, base);
        value.go(1.0, Duration::ZERO, Curve::OutCubic, base);
        assert_eq!(value.value(base), 1.0);
        assert!(!value.running(base));
    }

    #[test]
    fn the_pulse_rises_falls_and_loops_twice() {
        let base = Instant::now();
        let mut pulse = Pulse::new(false);
        pulse.restart(base);
        assert_eq!(pulse.value(base), 0.0);
        assert!((pulse.value(at(120, base)) - 1.0).abs() < 1e-9);
        assert!(pulse.value(at(250, base)) < 1.0);
        assert!(
            pulse.value(at(380, base)) < 1e-9,
            "down again after one loop"
        );
        assert!(
            (pulse.value(at(500, base)) - 1.0).abs() < 1e-9,
            "the second loop"
        );
        assert!(pulse.running(at(759, base)));
        assert!(!pulse.running(at(760, base)));
        assert!(pulse.finished(at(760, base)));
        pulse.collect();
        assert!(!pulse.finished(at(760, base)));
    }

    #[test]
    fn a_pulse_with_reduced_motion_is_over_at_once() {
        let base = Instant::now();
        let mut pulse = Pulse::new(true);
        pulse.restart(base);
        assert!(!pulse.running(base));
        assert_eq!(pulse.value(at(60, base)), 0.0);
        assert!(pulse.finished(base));
    }
}
