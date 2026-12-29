//! The curves and the poses of the window motion, which touch no tree: what each motion moves, over how long, and how far along
//! it is at each moment.
//!
//! A motion moves a window's picture (its node's `scale` and `opacity`, about the middle of its frame) between its resting look and
//! an away look. [`Kind::spec`] says how far away, how long it takes and on what curve each property goes; the compositor plays the
//! samples of [`Shape::samples`] as the timed write's curve.

/// The scale a dialog opens from and closes to along y: the tree refuses a scale of 0 (`bad-value`), so the line the dialog is
/// flattened to is a hundredth of its height.
pub const FLAT: f64 = 0.01;

/// How many intervals the sampled curves have: 100, so that the 0.45 of the open fade is a sample of its own.
pub const STEPS: usize = 100;

/// A curve from time `0..1` to progress `0..1`, exact at both ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ease {
    /// `1 - 2^(-10 t)`, and 1 at the end: nearly all of the way in the first third.
    OutExpo,
    /// `1 - (1 - t)^2`: fast away, slow into place.
    OutQuad,
}

impl Ease {
    /// The progress at time `t`, which is clamped to `0..1`.
    pub fn at(self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::OutExpo if t >= 1.0 => 1.0,
            Self::OutExpo => 1.0 - 2f64.powf(-10.0 * t),
            Self::OutQuad => 1.0 - (1.0 - t).powi(2),
        }
    }
}

/// How one property's progress goes with the time of its motion: an [`Ease`] that takes the first `within` of the time, and holds
/// its end for the rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub ease: Ease,
    /// The share of the motion's time the property takes to get there, above 0 and at most 1.
    pub within: f64,
}

impl Shape {
    const fn whole(ease: Ease) -> Self {
        Self { ease, within: 1.0 }
    }

    /// The progress at time `t` of the motion, `0..1`.
    pub fn at(self, t: f64) -> f64 {
        self.ease.at(t.clamp(0.0, 1.0) / self.within)
    }

    /// The curve as the compositor takes it: `STEPS + 1` progress values, spread evenly over the motion's time, the first exactly 0
    /// and the last exactly 1. The compositor interpolates linearly between them: with 100 intervals the largest gap to the true
    /// curve is under 0.3 % of the travel.
    pub fn samples(self) -> Vec<f64> {
        let mut samples: Vec<f64> = (0..=STEPS)
            .map(|step| self.at(step as f64 / STEPS as f64))
            .collect();
        samples[0] = 0.0;
        samples[STEPS] = 1.0;
        samples
    }
}

/// Which motion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A window appears.
    Open,
    /// A window goes.
    Close,
    /// A dialog appears.
    DialogOpen,
    /// A dialog goes.
    DialogClose,
}

/// What a motion does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spec {
    /// How long it takes, in milliseconds.
    pub millis: f64,
    /// The scale of the away look, as a share of the resting scale, along x and y.
    pub away_scale: [f64; 2],
    /// The opacity of the away look, as a share of the resting opacity; `None` when the opacity does not move.
    pub away_opacity: Option<f64>,
    pub scale: Shape,
    pub opacity: Shape,
}

impl Kind {
    /// The name the log and `window-motion::history` give it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Close => "close",
            Self::DialogOpen => "dialog-open",
            Self::DialogClose => "dialog-close",
        }
    }

    /// Whether the window comes from its away look to rest, as against going from where it is to the away look.
    pub fn arrives(self) -> bool {
        matches!(self, Self::Open | Self::DialogOpen)
    }

    /// The motion.
    pub fn spec(self) -> Spec {
        match self {
            // The scale goes 0.9 to 1 on the whole time; the fade is done by 0.45 of it.
            Self::Open => Spec {
                millis: 280.0,
                away_scale: [0.9, 0.9],
                away_opacity: Some(0.0),
                scale: Shape::whole(Ease::OutExpo),
                opacity: Shape {
                    ease: Ease::OutExpo,
                    within: 0.45,
                },
            },
            Self::Close => Spec {
                millis: 180.0,
                away_scale: [0.94, 0.94],
                away_opacity: Some(0.0),
                scale: Shape::whole(Ease::OutQuad),
                opacity: Shape::whole(Ease::OutQuad),
            },
            // A dialog opens from a flat line to its height, and closes back to one; only its opening fades.
            Self::DialogOpen => Spec {
                millis: 100.0,
                away_scale: [1.0, FLAT],
                away_opacity: Some(0.0),
                scale: Shape::whole(Ease::OutQuad),
                opacity: Shape::whole(Ease::OutQuad),
            },
            Self::DialogClose => Spec {
                millis: 100.0,
                away_scale: [1.0, FLAT],
                away_opacity: None,
                scale: Shape::whole(Ease::OutQuad),
                opacity: Shape::whole(Ease::OutQuad),
            },
        }
    }
}

/// The y of the pivot, as a share of the window's height, that puts it in the middle of the window and the frame above it: the
/// frame is `top` pixels high and stands over the window, so the middle is half the way between the top of the frame and the bottom
/// of the window. 0.5 when the window has no height.
pub fn pivot_y(height: f64, top: f64) -> f64 {
    if height > 0.0 {
        (height - top) / (2.0 * height)
    } else {
        0.5
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(left: f64, right: f64) -> bool {
        (left - right).abs() < 1e-9
    }

    #[test]
    fn the_curves_are_exact_at_both_ends() {
        for ease in [Ease::OutExpo, Ease::OutQuad] {
            assert_eq!(ease.at(0.0), 0.0);
            assert_eq!(ease.at(1.0), 1.0);
            assert_eq!(ease.at(-3.0), 0.0);
            assert_eq!(ease.at(7.0), 1.0);
        }
    }

    #[test]
    fn out_expo_and_out_quad_are_the_formulas_of_the_design() {
        assert!(near(Ease::OutExpo.at(0.1), 0.5));
        assert!(near(Ease::OutExpo.at(0.3), 0.875));
        assert!(near(Ease::OutQuad.at(0.2), 0.36));
        assert!(near(Ease::OutQuad.at(0.5), 0.75));
    }

    #[test]
    fn the_open_fade_is_done_at_45_percent_of_the_time_and_the_scale_is_not() {
        let open = Kind::Open.spec();
        assert_eq!(open.opacity.at(0.45), 1.0);
        assert_eq!(open.opacity.at(0.9), 1.0);
        assert!(open.scale.at(0.45) < 1.0);
        assert!(near(open.scale.at(0.1), 0.5));
        assert!(near(open.opacity.at(0.045), 0.5));
    }

    #[test]
    fn the_samples_start_at_0_end_at_1_and_never_go_back() {
        for kind in [Kind::Open, Kind::Close, Kind::DialogOpen, Kind::DialogClose] {
            let spec = kind.spec();
            for shape in [spec.scale, spec.opacity] {
                let samples = shape.samples();
                assert_eq!(samples.len(), STEPS + 1);
                assert_eq!(samples[0], 0.0);
                assert_eq!(samples[STEPS], 1.0);
                assert!(
                    samples.windows(2).all(|pair| pair[1] >= pair[0]),
                    "{kind:?}"
                );
            }
        }
    }

    #[test]
    fn the_sampled_curve_stays_within_a_third_of_a_percent_of_the_true_one() {
        for kind in [Kind::Open, Kind::Close, Kind::DialogOpen] {
            let spec = kind.spec();
            for shape in [spec.scale, spec.opacity] {
                let samples = shape.samples();
                for thousandth in 0..=1000 {
                    let t = f64::from(thousandth) / 1000.0;
                    let at = t * STEPS as f64;
                    let index = (at.floor() as usize).min(STEPS - 1);
                    let fraction = at - index as f64;
                    let sampled = samples[index] + (samples[index + 1] - samples[index]) * fraction;
                    assert!(
                        (sampled - shape.at(t)).abs() < 0.003,
                        "{kind:?} at {t}: {sampled} against {}",
                        shape.at(t)
                    );
                }
            }
        }
    }

    #[test]
    fn the_numbers_of_each_motion_are_the_design() {
        let open = Kind::Open.spec();
        assert_eq!((open.millis, open.away_scale), (280.0, [0.9, 0.9]));
        let close = Kind::Close.spec();
        assert_eq!((close.millis, close.away_scale), (180.0, [0.94, 0.94]));
        assert_eq!(close.away_opacity, Some(0.0));
        let dialog = Kind::DialogOpen.spec();
        assert_eq!((dialog.millis, dialog.away_scale), (100.0, [1.0, FLAT]));
        assert_eq!(Kind::DialogClose.spec().away_opacity, None);
        assert!(Kind::Open.arrives() && Kind::DialogOpen.arrives());
        assert!(!Kind::Close.arrives() && !Kind::DialogClose.arrives());
    }

    #[test]
    fn the_pivot_is_the_middle_of_the_frame_and_the_window() {
        assert!(near(pivot_y(400.0, 0.0), 0.5));
        // A 400 px window under a 40 px bar: the middle of the 440 px they take is 180 px under the window's top edge.
        assert!(near(pivot_y(400.0, 40.0) * 400.0, 180.0));
        assert!(near(pivot_y(0.0, 40.0), 0.5));
    }
}
