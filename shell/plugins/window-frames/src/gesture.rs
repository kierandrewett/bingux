//! The pointer on a frame's bar, as a state machine: what a press, a motion and a release add up to. No compositor is touched here;
//! [`crate`] asks the std library for the window actions the outcomes name.
//!
//! A left press on the bar waits: held and moved [`DRAG_THRESHOLD`] it becomes a move of the window, and a second press within
//! [`DOUBLE_CLICK`] of the first is a double click. A middle or right press is a click at once.

use std::time::{Duration, Instant};

/// Two presses on the bar this close together are a double click.
pub const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// How far the pointer goes from a press on the bar before the press becomes a move, in logical pixels.
pub const DRAG_THRESHOLD: f64 = 4.0;

/// The evdev codes of the pointer's buttons.
pub const BTN_LEFT: u64 = 0x110;
pub const BTN_RIGHT: u64 = 0x111;
pub const BTN_MIDDLE: u64 = 0x112;

/// A click on the bar that runs the titlebar action of the window settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    Double,
    Middle,
    Right,
}

/// What a left press on the bar has become.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Left {
    /// No button is held on the bar.
    Up,
    /// Held at `at` (the bar's coordinates) and `root` (the output's): it becomes a move once the pointer has travelled.
    Down { at: (f64, f64), root: (f64, f64) },
    /// Held, and the window is being moved.
    Moving,
}

/// One bar's pointer.
#[derive(Debug)]
pub struct Bar {
    left: Left,
    last_press: Option<Instant>,
}

impl Default for Bar {
    fn default() -> Self {
        Self::new()
    }
}

impl Bar {
    pub fn new() -> Self {
        Self {
            left: Left::Up,
            last_press: None,
        }
    }

    /// A press of `button` at `at` in the bar's coordinates, `root` in the output's, at `now`: the click it is, if it is one.
    pub fn press(
        &mut self,
        button: u64,
        at: (f64, f64),
        root: (f64, f64),
        now: Instant,
    ) -> Option<Click> {
        match button {
            BTN_LEFT => {
                let double = self
                    .last_press
                    .is_some_and(|before| now - before < DOUBLE_CLICK);
                self.last_press = (!double).then_some(now);
                self.left = if double {
                    Left::Up
                } else {
                    Left::Down { at, root }
                };
                double.then_some(Click::Double)
            }
            BTN_MIDDLE => Some(Click::Middle),
            BTN_RIGHT => Some(Click::Right),
            _ => None,
        }
    }

    /// The pointer moved to `at` with the left button held: where the window's move starts from (in the output's coordinates) once
    /// the pointer has gone [`DRAG_THRESHOLD`], and then not again until [`started`](Self::started) says how it went.
    pub fn motion(&self, at: (f64, f64)) -> Option<(f64, f64)> {
        match self.left {
            Left::Down { at: from, root }
                if (at.0 - from.0).hypot(at.1 - from.1) >= DRAG_THRESHOLD =>
            {
                Some(root)
            }
            _ => None,
        }
    }

    /// The window was asked to move: whether it did. A press that became a move is not the first click of a double click; a window
    /// the drag does not take (one a tiling layout places) stays put until the next press.
    pub fn started(&mut self, moved: bool) {
        if moved {
            self.left = Left::Moving;
            self.last_press = None;
        } else {
            self.left = Left::Up;
        }
    }

    /// The left button came up: whether a move it started ends.
    pub fn release(&mut self) -> bool {
        std::mem::replace(&mut self.left, Left::Up) == Left::Moving
    }
}

/// Whether a window asked to close is on its way out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Closing {
    #[default]
    Open,
    /// Fading out, or asked to close and not yet gone.
    Fading,
}

/// The fade on close: out over 0.18 s, as the window shrinks to 0.92 of its size.
pub const CLOSE_FADE_MS: u32 = 180;
/// A window still there this long after it was asked to close comes back.
pub const CLOSE_RESTORE_MS: u32 = 1500;
/// The fade back in of a window that stayed open, in seconds.
pub const RESTORE_SECONDS: f64 = 0.12;
/// How far the window shrinks while it fades out.
pub const CLOSE_SCALE: f64 = 0.92;

impl Closing {
    /// A close button was released: whether this is the one that starts the fade (a second one while it fades does nothing).
    pub fn begin(&mut self) -> bool {
        std::mem::replace(self, Closing::Fading) == Closing::Open
    }

    /// The window stayed after the time it was given: it is open again.
    pub fn end(&mut self) {
        *self = Closing::Open;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: u64, base: Instant) -> Instant {
        base + Duration::from_millis(ms)
    }

    #[test]
    fn a_press_held_and_moved_four_pixels_becomes_the_windows_move_from_where_it_went_down() {
        let now = Instant::now();
        let mut bar = Bar::new();
        assert_eq!(bar.press(BTN_LEFT, (10.0, 10.0), (110.0, 60.0), now), None);
        assert_eq!(bar.motion((12.0, 12.0)), None, "2.8 px is not yet a move");
        assert_eq!(bar.motion((14.0, 10.0)), Some((110.0, 60.0)), "4 px is");
        bar.started(true);
        assert_eq!(
            bar.motion((200.0, 10.0)),
            None,
            "a move that has started is not asked for again"
        );
        assert!(bar.release(), "the release ends the move");
        assert!(!bar.release(), "and only once");
    }

    #[test]
    fn a_move_the_window_refuses_waits_for_the_next_press() {
        let now = Instant::now();
        let mut bar = Bar::new();
        bar.press(BTN_LEFT, (0.0, 0.0), (0.0, 0.0), now);
        assert!(bar.motion((9.0, 0.0)).is_some());
        bar.started(false);
        assert_eq!(bar.motion((30.0, 0.0)), None);
        assert!(!bar.release());
    }

    #[test]
    fn two_left_presses_within_400_ms_are_a_double_click_and_a_third_starts_again() {
        let now = Instant::now();
        let mut bar = Bar::new();
        assert_eq!(bar.press(BTN_LEFT, (0.0, 0.0), (0.0, 0.0), now), None);
        bar.release();
        assert_eq!(
            bar.press(BTN_LEFT, (0.0, 0.0), (0.0, 0.0), at(399, now)),
            Some(Click::Double)
        );
        bar.release();
        assert_eq!(
            bar.press(BTN_LEFT, (0.0, 0.0), (0.0, 0.0), at(500, now)),
            None,
            "the double click used both presses"
        );
        assert_eq!(
            bar.press(BTN_LEFT, (0.0, 0.0), (0.0, 0.0), at(900, now)),
            None,
            "400 ms after the first is too late"
        );
        assert_eq!(
            bar.press(BTN_LEFT, (0.0, 0.0), (0.0, 0.0), at(1000, now)),
            Some(Click::Double)
        );
    }

    #[test]
    fn a_press_that_became_a_move_is_not_the_first_click_of_a_double_click() {
        let now = Instant::now();
        let mut bar = Bar::new();
        bar.press(BTN_LEFT, (0.0, 0.0), (0.0, 0.0), now);
        bar.started(true);
        bar.release();
        assert_eq!(
            bar.press(BTN_LEFT, (0.0, 0.0), (0.0, 0.0), at(100, now)),
            None
        );
    }

    #[test]
    fn the_middle_and_right_buttons_click_at_once_and_others_do_nothing() {
        let now = Instant::now();
        let mut bar = Bar::new();
        assert_eq!(
            bar.press(BTN_MIDDLE, (0.0, 0.0), (0.0, 0.0), now),
            Some(Click::Middle)
        );
        assert_eq!(
            bar.press(BTN_RIGHT, (0.0, 0.0), (0.0, 0.0), now),
            Some(Click::Right)
        );
        assert_eq!(bar.press(0x113, (0.0, 0.0), (0.0, 0.0), now), None);
        assert_eq!(bar.motion((50.0, 0.0)), None, "none of them starts a move");
    }

    #[test]
    fn a_second_close_while_the_window_fades_does_nothing() {
        let mut closing = Closing::default();
        assert!(closing.begin());
        assert!(!closing.begin());
        closing.end();
        assert!(closing.begin(), "a window that stayed can be closed again");
    }
}
