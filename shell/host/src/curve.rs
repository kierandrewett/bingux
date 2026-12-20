//! Easing curves, sampled for the compositor.
//!
//! A timed write takes a list of progress samples, spread evenly over its duration, which the compositor interpolates
//! linearly (`Timing::samples`). [`Curve`] is the shell's vocabulary of curves, with the formulas of Qt Quick's easing
//! types, so a surface ported from QML moves along the same line; [`Curve::sample`] turns one into the list.

use std::f64::consts::{FRAC_PI_2, PI};

/// The overshoot of the `Back` curves when none is given: Qt's `QEasingCurve::overshoot` default.
pub const BACK_OVERSHOOT: f64 = 1.70158;

/// A curve from progress 0..1 to eased progress, 0 at 0 and 1 at 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    /// A straight line.
    Linear,
    /// `t²` eased in.
    InQuad,
    /// `t²` eased out.
    OutQuad,
    /// `t²` eased in and out.
    InOutQuad,
    /// `t³` eased in.
    InCubic,
    /// `t³` eased out.
    OutCubic,
    /// `t³` eased in and out.
    InOutCubic,
    /// `t⁴` eased in.
    InQuart,
    /// `t⁴` eased out.
    OutQuart,
    /// `t⁴` eased in and out.
    InOutQuart,
    /// `t⁵` eased in.
    InQuint,
    /// `t⁵` eased out.
    OutQuint,
    /// `t⁵` eased in and out.
    InOutQuint,
    /// A sine eased in.
    InSine,
    /// A sine eased out.
    OutSine,
    /// A sine eased in and out.
    InOutSine,
    /// An exponential eased in.
    InExpo,
    /// An exponential eased out.
    OutExpo,
    /// An exponential eased in and out.
    InOutExpo,
    /// A circle eased in.
    InCirc,
    /// A circle eased out.
    OutCirc,
    /// A circle eased in and out.
    InOutCirc,
    /// Pulls back before it goes, by `overshoot` ([`BACK_OVERSHOOT`] is Qt's default).
    InBack(f64),
    /// Goes past 1 and settles back, by `overshoot`.
    OutBack(f64),
    /// Both.
    InOutBack(f64),
    /// A CSS `cubic-bezier(x1, y1, x2, y2)`.
    Bezier(f64, f64, f64, f64),
}

impl Curve {
    /// Qt's `Easing.OutBack` with its default overshoot.
    pub const OUT_BACK: Self = Self::OutBack(BACK_OVERSHOOT);

    /// The eased progress at `t`, which is clamped to 0..1. The ends are exact.
    pub fn value(self, t: f64) -> f64 {
        if t.is_nan() || t <= 0.0 {
            return 0.0;
        }
        if t >= 1.0 {
            return 1.0;
        }
        match self {
            Self::Linear => t,
            Self::InQuad => t * t,
            Self::OutQuad => -t * (t - 2.0),
            Self::InOutQuad => {
                let t = t * 2.0;
                if t < 1.0 {
                    0.5 * t * t
                } else {
                    let t = t - 1.0;
                    -0.5 * (t * (t - 2.0) - 1.0)
                }
            }
            Self::InCubic => t * t * t,
            Self::OutCubic => {
                let t = t - 1.0;
                t * t * t + 1.0
            }
            Self::InOutCubic => {
                let t = t * 2.0;
                if t < 1.0 {
                    0.5 * t * t * t
                } else {
                    let t = t - 2.0;
                    0.5 * (t * t * t + 2.0)
                }
            }
            Self::InQuart => t.powi(4),
            Self::OutQuart => 1.0 - (t - 1.0).powi(4),
            Self::InOutQuart => {
                let t = t * 2.0;
                if t < 1.0 {
                    0.5 * t.powi(4)
                } else {
                    let t = t - 2.0;
                    -0.5 * (t.powi(4) - 2.0)
                }
            }
            Self::InQuint => t.powi(5),
            Self::OutQuint => (t - 1.0).powi(5) + 1.0,
            Self::InOutQuint => {
                let t = t * 2.0;
                if t < 1.0 {
                    0.5 * t.powi(5)
                } else {
                    let t = t - 2.0;
                    0.5 * (t.powi(5) + 2.0)
                }
            }
            Self::InSine => 1.0 - (t * FRAC_PI_2).cos(),
            Self::OutSine => (t * FRAC_PI_2).sin(),
            Self::InOutSine => -0.5 * ((PI * t).cos() - 1.0),
            Self::InExpo => 2f64.powf(10.0 * (t - 1.0)) - 0.001,
            Self::OutExpo => 1.001 * (1.0 - 2f64.powf(-10.0 * t)),
            Self::InOutExpo => {
                let t = t * 2.0;
                if t < 1.0 {
                    0.5 * 2f64.powf(10.0 * (t - 1.0)) - 0.0005
                } else {
                    0.5 * 1.0005 * (2.0 - 2f64.powf(-10.0 * (t - 1.0)))
                }
            }
            Self::InCirc => 1.0 - (1.0 - t * t).sqrt(),
            Self::OutCirc => {
                let t = t - 1.0;
                (1.0 - t * t).sqrt()
            }
            Self::InOutCirc => {
                let t = t * 2.0;
                if t < 1.0 {
                    -0.5 * ((1.0 - t * t).sqrt() - 1.0)
                } else {
                    let t = t - 2.0;
                    0.5 * ((1.0 - t * t).sqrt() + 1.0)
                }
            }
            Self::InBack(s) => t * t * ((s + 1.0) * t - s),
            Self::OutBack(s) => {
                let t = t - 1.0;
                t * t * ((s + 1.0) * t + s) + 1.0
            }
            Self::InOutBack(s) => {
                let s = s * 1.525;
                let t = t * 2.0;
                if t < 1.0 {
                    0.5 * (t * t * ((s + 1.0) * t - s))
                } else {
                    let t = t - 2.0;
                    0.5 * (t * t * ((s + 1.0) * t + s) + 2.0)
                }
            }
            Self::Bezier(x1, y1, x2, y2) => bezier(t, x1, y1, x2, y2),
        }
    }

    /// `count` samples (at least 2) of the curve, evenly spaced over progress, for a timed write. The first is exactly 0
    /// and the last exactly 1, which the compositor requires.
    pub fn sample(self, count: usize) -> Vec<f64> {
        let count = count.max(2);
        let last = (count - 1) as f64;
        let mut samples: Vec<f64> = (0..count)
            .map(|index| self.value(index as f64 / last))
            .collect();
        samples[0] = 0.0;
        samples[count - 1] = 1.0;
        samples
    }

    /// Samples fine enough for a write of `seconds`: one per frame of a 60 Hz display, at least 8 and at most 64.
    pub fn sample_for(self, seconds: f64) -> Vec<f64> {
        let frames = (seconds * 60.0).ceil();
        let frames = if frames.is_finite() {
            frames as usize
        } else {
            8
        };
        self.sample(frames.clamp(8, 64) + 1)
    }
}

/// The y of a CSS cubic Bézier at time `x`: the curve's parameter is found by bisection, which cannot fail to converge on a
/// monotone x(s) and costs 30 steps.
fn bezier(x: f64, x1: f64, y1: f64, x2: f64, y2: f64) -> f64 {
    let at = |s: f64, a: f64, b: f64| {
        let u = 1.0 - s;
        3.0 * u * u * s * a + 3.0 * u * s * s * b + s * s * s
    };
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..30 {
        let mid = 0.5 * (low + high);
        if at(mid, x1, x2) < x {
            low = mid;
        } else {
            high = mid;
        }
    }
    at(0.5 * (low + high), y1, y2)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Curve; 25] = [
        Curve::Linear,
        Curve::InQuad,
        Curve::OutQuad,
        Curve::InOutQuad,
        Curve::InCubic,
        Curve::OutCubic,
        Curve::InOutCubic,
        Curve::InQuart,
        Curve::OutQuart,
        Curve::InOutQuart,
        Curve::InQuint,
        Curve::OutQuint,
        Curve::InOutQuint,
        Curve::InSine,
        Curve::OutSine,
        Curve::InOutSine,
        Curve::InExpo,
        Curve::OutExpo,
        Curve::InOutExpo,
        Curve::InCirc,
        Curve::OutCirc,
        Curve::InOutCirc,
        Curve::InBack(BACK_OVERSHOOT),
        Curve::OutBack(BACK_OVERSHOOT),
        Curve::Bezier(0.25, 0.1, 0.25, 1.0),
    ];

    #[test]
    fn every_curve_starts_at_zero_and_ends_at_one() {
        for curve in ALL {
            let samples = curve.sample(33);
            assert_eq!(samples[0], 0.0, "{curve:?}");
            assert_eq!(samples[32], 1.0, "{curve:?}");
            assert!(samples.iter().all(|value| value.is_finite()), "{curve:?}");
        }
    }

    #[test]
    fn out_cubic_matches_qt_at_the_quarter_points() {
        let curve = Curve::OutCubic;
        assert!((curve.value(0.25) - 0.578_125).abs() < 1e-12);
        assert!((curve.value(0.5) - 0.875).abs() < 1e-12);
        assert!((curve.value(0.75) - 0.984_375).abs() < 1e-12);
    }

    #[test]
    fn in_out_quad_is_symmetric_about_the_middle() {
        let curve = Curve::InOutQuad;
        assert!((curve.value(0.5) - 0.5).abs() < 1e-12);
        for step in 1..10 {
            let t = f64::from(step) / 20.0;
            assert!(
                (curve.value(t) + curve.value(1.0 - t) - 1.0).abs() < 1e-12,
                "t = {t}"
            );
        }
    }

    #[test]
    fn out_back_overshoots_one_and_settles() {
        let samples = Curve::OUT_BACK.sample(65);
        let peak = samples.iter().copied().fold(f64::MIN, f64::max);
        assert!(
            peak > 1.09 && peak < 1.11,
            "Qt's default overshoot peaks near 1.1, got {peak}"
        );
        assert_eq!(samples[64], 1.0);
    }

    #[test]
    fn a_bezier_of_a_straight_line_is_linear() {
        let curve = Curve::Bezier(1.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0);
        for step in 0..=10 {
            let t = f64::from(step) / 10.0;
            assert!((curve.value(t) - t).abs() < 1e-6, "t = {t}");
        }
    }

    #[test]
    fn sample_for_scales_with_the_duration_inside_its_bounds() {
        assert_eq!(Curve::OutCubic.sample_for(0.05).len(), 9);
        assert_eq!(Curve::OutCubic.sample_for(0.5).len(), 31);
        assert_eq!(Curve::OutCubic.sample_for(10.0).len(), 65);
        assert_eq!(Curve::Linear.sample(0).len(), 2);
    }
}
