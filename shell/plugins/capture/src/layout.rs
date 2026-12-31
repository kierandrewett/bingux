//! Where the toolbar is, and how it moves between its two pages (`CaptureTool.qml:1061-1107`).
//!
//! The card is 320 by 176 with the compact page and grows to 360 by the settings page's height with the settings page. It sits 24 px
//! above the bottom of the output and centred until a drag moves it, and then it is held 24 px inside the output. Three numbers run
//! with an out-cubic curve and retarget from where they are, as a QML `Behavior` does: `settingsProgress` (160 ms, which page shows),
//! `resizeProgress` (180 ms, how big the card is) and `settingsHeight` (180 ms).

use std::time::{Duration, Instant};

/// The compact card.
pub const COMPACT: (f64, f64) = (320.0, 176.0);
/// The settings card's width.
pub const EXPANDED_WIDTH: f64 = 360.0;
/// How far the card stays from the output's edges once it has been moved, and from the bottom when it has not.
const MARGIN: f64 = 24.0;
/// The room the settings page leaves above itself (`screen.height - 64`).
const ROOM: f64 = 64.0;
/// The card's bottom gap in the compact page: its top is 200 px above the bottom (`controls.screen.height - 200`).
const COMPACT_BOTTOM: f64 = 200.0;

/// A rectangle in an output's own pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Card {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
}

/// Where the card is on an output of `output`, `moved` being where a drag put its top left, `resize` the card's growth (0 to 1) and
/// `settings_height` the settings page's height. Also the places of the two pages' top left corners, relative to the card.
///
/// The card is on whole pixels at every step: each edge is rounded, not each of the place and the size. The host rounds a card's size
/// but not its place, so a card placed at 795.13 with a size of 330 has its bottom edge at 1056.1 one frame and 1055.6 the next while
/// it grows with the bottom held, and its outline and the text on it are resampled between pixels. Rounded by edges, a card that
/// grows with its bottom edge held keeps that edge on one row all the way.
pub fn place(
    output: (f64, f64),
    moved: Option<(f64, f64)>,
    resize: f64,
    settings_height: f64,
) -> (Card, (f64, f64), (f64, f64)) {
    let (width, height) = output;
    let held = |low: f64, high: f64, value: f64| value.min(high).max(low);
    let (compact_x, compact_y, expanded_x, expanded_y) = match moved {
        None => (
            (width - COMPACT.0) / 2.0,
            height - COMPACT_BOTTOM,
            (width - EXPANDED_WIDTH) / 2.0,
            height - settings_height - MARGIN,
        ),
        Some((x, y)) => (
            held(MARGIN, width - COMPACT.0 - MARGIN, x),
            held(MARGIN, height - COMPACT_BOTTOM, y),
            held(MARGIN, width - EXPANDED_WIDTH - MARGIN, x),
            held(MARGIN, height - settings_height - MARGIN, y),
        ),
    };
    let x = compact_x + (expanded_x - compact_x) * resize;
    let y = compact_y + (expanded_y - compact_y) * resize;
    let right = x + COMPACT.0 + (EXPANDED_WIDTH - COMPACT.0) * resize;
    let bottom = y + COMPACT.1 + (settings_height - COMPACT.1) * resize;
    let card = Card {
        x: x.round(),
        y: y.round(),
        width: right.round() - x.round(),
        height: bottom.round() - y.round(),
    };
    (
        card,
        (compact_x - card.x, compact_y - card.y),
        (expanded_x - card.x, expanded_y - card.y),
    )
}

/// The settings page's height on an output of `height`: what its content needs, less than the output leaves.
pub fn settings_height(content: f64, output_height: f64) -> f64 {
    content.min(output_height - ROOM)
}

/// A number that moves to a new target along out cubic, from wherever it is.
#[derive(Clone, Copy, Debug)]
pub struct Tween {
    from: f64,
    to: f64,
    /// When it set out; `None` for a move that waits for the next frame to say when it started.
    started: Option<Instant>,
    duration: Duration,
}

impl Tween {
    /// A number at rest at `value`.
    pub fn at(value: f64, now: Instant) -> Self {
        Self {
            from: value,
            to: value,
            started: Some(now),
            duration: Duration::ZERO,
        }
    }

    /// The value at `now`.
    pub fn value(&self, now: Instant) -> f64 {
        if self.duration.is_zero() {
            return self.to;
        }
        let Some(started) = self.started else {
            return self.from;
        };
        let elapsed = now.saturating_duration_since(started);
        if elapsed >= self.duration {
            return self.to;
        }
        let t = elapsed.as_secs_f64() / self.duration.as_secs_f64();
        self.from + (self.to - self.from) * out_cubic(t)
    }

    /// Where it is going.
    pub fn target(&self) -> f64 {
        self.to
    }

    /// Whether it is still moving at `now`.
    pub fn running(&self, now: Instant) -> bool {
        if self.from == self.to || self.duration.is_zero() {
            return false;
        }
        self.started
            .is_none_or(|started| now.saturating_duration_since(started) < self.duration)
    }

    /// Sets a new target, reached in `ms` (at once when 0), from where the number is at `now`. A target it already has changes
    /// nothing.
    pub fn go(&mut self, to: f64, ms: u64, now: Instant) {
        if to == self.to {
            return;
        }
        self.from = self.value(now);
        self.to = to;
        self.started = Some(now);
        self.duration = Duration::from_millis(ms);
    }

    /// [`go`](Self::go) for a move that starts at the next frame: `last` is the time of the last frame, which says where the number
    /// is now, and the time the move starts at is the one [`begin`](Self::begin) is given.
    pub fn go_at_next_frame(&mut self, to: f64, ms: u64, last: Instant) {
        if to == self.to {
            return;
        }
        self.from = self.value(last);
        self.to = to;
        self.started = None;
        self.duration = Duration::from_millis(ms);
    }

    /// A frame at `now`: a move that was waiting for one starts.
    pub fn begin(&mut self, now: Instant) {
        if self.started.is_none() {
            self.started = Some(now);
        }
    }
}

/// `Easing.OutCubic`.
fn out_cubic(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0) - 1.0;
    t * t * t + 1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    const HD: (f64, f64) = (1920.0, 1080.0);

    #[test]
    fn the_compact_card_is_centred_and_200_px_up_from_the_bottom() {
        let (card, ..) = place(HD, None, 0.0, 455.0);
        assert_eq!(
            (card.x, card.y, card.width, card.height),
            (800.0, 880.0, 320.0, 176.0)
        );
    }

    #[test]
    fn the_settings_card_is_360_wide_and_ends_24_px_above_the_bottom() {
        let (card, ..) = place(HD, None, 1.0, 455.0);
        assert_eq!(
            (card.x, card.y, card.width, card.height),
            (780.0, 601.0, 360.0, 455.0)
        );
        assert_eq!(card.y + card.height, 1080.0 - 24.0);
    }

    #[test]
    fn half_way_the_card_is_half_way_in_each_number_and_the_pages_stay_where_the_output_has_them() {
        let (card, compact, options) = place(HD, None, 0.5, 456.0);
        assert_eq!(
            (card.x, card.y, card.width, card.height),
            (790.0, 740.0, 340.0, 316.0)
        );
        // The page's top left on the output is the card's plus its offset: it is the same at every step.
        assert_eq!((card.x + compact.0, card.y + compact.1), (800.0, 880.0));
        assert_eq!((card.x + options.0, card.y + options.1), (780.0, 600.0));
    }

    #[test]
    fn the_card_is_on_whole_pixels_and_keeps_its_bottom_on_one_row_while_it_grows() {
        // A height with a fraction, as the settings page's rows add up to.
        for height in [393.04, 455.0, 518.3] {
            let bottom = HD.1 - 24.0;
            for step in 0..=100 {
                let progress = f64::from(step) / 100.0;
                let eased = out_cubic(progress);
                let (card, ..) = place(HD, None, eased, height);
                for number in [card.x, card.y, card.width, card.height] {
                    assert_eq!(number, number.round(), "{card:?} at {progress}");
                }
                assert_eq!(card.y + card.height, bottom, "{card:?} at {progress}");
                assert!(
                    (card.x * 2.0 + card.width - HD.0).abs() <= 1.0,
                    "the card is off the middle by more than a pixel: {card:?} at {progress}"
                );
            }
        }
    }

    #[test]
    fn a_dragged_card_is_held_24_px_inside_the_output() {
        let (card, ..) = place(HD, Some((-50.0, -50.0)), 0.0, 455.0);
        assert_eq!((card.x, card.y), (24.0, 24.0));
        let (card, ..) = place(HD, Some((5000.0, 5000.0)), 0.0, 455.0);
        assert_eq!((card.x, card.y), (1920.0 - 344.0, 1080.0 - 200.0));
        let (card, ..) = place(HD, Some((5000.0, 5000.0)), 1.0, 455.0);
        assert_eq!((card.x, card.y), (1920.0 - 384.0, 1080.0 - 455.0 - 24.0));
    }

    #[test]
    fn the_settings_page_is_never_taller_than_the_output_less_64() {
        assert_eq!(settings_height(455.0, 1080.0), 455.0);
        assert_eq!(settings_height(900.0, 600.0), 536.0);
    }

    #[test]
    fn a_tween_runs_out_cubic_and_retargets_from_where_it_is() {
        let start = Instant::now();
        let mut tween = Tween::at(0.0, start);
        tween.go(1.0, 160, start);
        assert_eq!(tween.value(start), 0.0);
        let half = start + Duration::from_millis(80);
        assert!(
            (tween.value(half) - 0.875).abs() < 1e-9,
            "out cubic at half time"
        );
        assert!(tween.running(half));
        assert_eq!(tween.value(start + Duration::from_millis(160)), 1.0);
        // Turning back half way starts from the value it had.
        tween.go(0.0, 160, half);
        assert!((tween.value(half) - 0.875).abs() < 1e-9);
        assert_eq!(tween.value(half + Duration::from_millis(160)), 0.0);
        // The same target again changes nothing.
        let before = tween.value(half + Duration::from_millis(40));
        tween.go(0.0, 160, half + Duration::from_millis(40));
        assert_eq!(tween.value(half + Duration::from_millis(40)), before);
        // No time is no motion.
        tween.go(1.0, 0, half);
        assert_eq!(tween.value(half), 1.0);
        // A move that waits for the next frame starts at that frame's time, whatever the clock of the one that asked.
        let mut late = Tween::at(0.0, start);
        late.go_at_next_frame(1.0, 160, start);
        assert!(late.running(start) && late.value(start) == 0.0);
        late.begin(half);
        assert_eq!(late.value(half), 0.0);
        assert!((late.value(half + Duration::from_millis(80)) - 0.875).abs() < 1e-9);
    }
}
