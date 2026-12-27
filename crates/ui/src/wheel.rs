//! How far a wheel notch moves a view or a control, declared once per view.
//!
//! The QML shell sets the distance per surface: a data table moves four rows a notch, a notification list 160 px, a
//! volume slider one 5 % step, the dock row 120 px. bingux-ui used to turn every line notch into one fixed distance
//! (`BINGUX_WHEEL_STEP`, 64 px) and every surface lived with it. A [`WheelStep`] is the declaration instead, the same for
//! every caller:
//!
//! | Constructor | A line notch moves | A touchpad's delta | Rounding |
//! | --- | --- | --- | --- |
//! | [`WheelStep::pixels`]`(per_notch)` | `per_notch` px | as it is | none |
//! | [`WheelStep::rows`]`(per_notch, row)` | `per_notch` rows of `row` px | one row for each `row` px | whole rows, the rest kept |
//! | [`WheelStep::steps`]`(per_notch, pixels)` | `per_notch` steps | one step for each `pixels` px | whole steps, the rest kept |
//!
//! [`WheelStep::smooth`] drops the rounding. [`WheelStep::default`] is the global 64 px a notch: the distance of every
//! view whose QML sets none.
//!
//! Where a step goes:
//!
//! - A scroll view: `ScrollView::wheel_steps` and `VirtualScrollView::wheel_steps` take a [`WheelSteps`] (one rule per axis,
//!   and the Shift-swapped sideways wheel when the QML gives it its own). The view keeps the remainders.
//! - A control that counts steps (`seek_slider(..).wheel(step, size)`, a pill's `on_wheel(step, f)`): it owns a
//!   [`WheelRemainder`] and asks [`WheelStep::units`] for what an event is worth.
//! - A plugin that hears the compositor's scroll axis: [`WheelStep::units_for_notches`] of the notches the host reports
//!   (`bingux_shell_host::content::notches`).
//!
//! A host's wheel notch is `BINGUX_WHEEL_STEP` px by the time a view sees it (the window driver and the embedded host
//! scale it), so a step divides that out: changing the variable moves only the views that declare nothing.

pub use freya_core::bingux_input::{WheelRemainder, WheelRemainders, WheelStep, WheelSteps};

#[cfg(test)]
mod tests {
    use freya_core::bingux_input::wheel_step;
    use freya_core::prelude::WheelSource;

    use super::*;

    #[test]
    fn the_default_step_is_the_global_distance() {
        let step = WheelStep::default();
        assert_eq!(
            step.units(WheelSource::Line, 2.0 * wheel_step()),
            2.0 * wheel_step()
        );
        assert_eq!(step.units(WheelSource::Pixel, 7.5), 7.5);
        assert_eq!(step.units(WheelSource::Custom, 30.0), 30.0);
    }

    #[test]
    fn a_pixel_step_moves_its_distance_a_notch_and_a_touchpad_as_is() {
        let step = WheelStep::pixels(136.0);
        assert_eq!(step.units(WheelSource::Line, wheel_step()), 136.0);
        assert_eq!(step.units(WheelSource::Line, -wheel_step()), -136.0);
        assert_eq!(step.units(WheelSource::Pixel, 9.0), 9.0);
        assert_eq!(step.units_for_notches(2.0), 272.0);
    }

    #[test]
    fn rows_count_whole_rows_and_keep_the_remainder() {
        let step = WheelStep::rows(4.0, 34.0);
        assert_eq!(step.line_pixels(), 136.0);
        let mut kept = WheelRemainder::default();
        // A high-resolution wheel: an eighth of a notch is half a row.
        let eighth = step.units(WheelSource::Line, wheel_step() / 8.0);
        assert_eq!(eighth, 0.5);
        assert_eq!(kept.take(&step, eighth), 0.0);
        assert_eq!(kept.take(&step, eighth), 1.0);
        // A touchpad: 34 px is a row.
        assert_eq!(kept.take(&step, step.units(WheelSource::Pixel, 51.0)), 1.0);
        assert_eq!(kept.take(&step, step.units(WheelSource::Pixel, 17.0)), 1.0);
        // The other way round.
        assert_eq!(kept.take(&step, -0.25), 0.0);
        assert_eq!(kept.take(&step, -0.75), -1.0);
    }

    #[test]
    fn a_smooth_step_keeps_nothing() {
        let step = WheelStep::steps(1.0, 40.0).smooth();
        let mut kept = WheelRemainder::default();
        assert_eq!(kept.take(&step, step.units(WheelSource::Pixel, 10.0)), 0.25);
        assert_eq!(kept.take(&step, step.units(WheelSource::Pixel, 10.0)), 0.25);
    }
}
