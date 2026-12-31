//! The pointer on a frame's bar, as a state machine: what a press, a motion and a release add up to. No compositor is touched here;
//! [`crate`] asks the std library for the window actions the outcomes name.
//!
//! The bar's root (bingux-ui's header bar) says which presses are on the bar and not on a window button
//! ([`WindowRequest::DragMove`](bingux_ui::embed::WindowRequest::DragMove)), and which are the double, middle and right click
//! ([`WindowRequest::Titlebar`](bingux_ui::embed::WindowRequest::Titlebar)). A left press on the bar waits here: held and moved
//! [`DRAG_THRESHOLD`] it becomes a move of the window.

/// How far the pointer goes from a press on the bar before the press becomes a move, in logical pixels.
pub const DRAG_THRESHOLD: f64 = 4.0;

/// The evdev code of the primary button.
pub const BTN_LEFT: u64 = 0x110;

/// What a left press on the bar has become.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Left {
    /// No press on the bar is held.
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
    /// Whether the primary button is down on the bar's node, whatever it went down on.
    held: bool,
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
            held: false,
        }
    }

    /// The primary button went down on the bar's node.
    pub fn button_down(&mut self) {
        self.held = true;
    }

    /// The root said the press that is held is on the bar's own area, at `at` in the bar's coordinates and `root` in the output's.
    /// A press that was released before the root said so (one turn heard both) is not held any more and starts nothing.
    pub fn press(&mut self, at: (f64, f64), root: (f64, f64)) {
        if self.held {
            self.left = Left::Down { at, root };
        }
    }

    /// The press became a double click, or something else the window's settings name: it is no move.
    pub fn cancel(&mut self) {
        self.left = Left::Up;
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

    /// The window was asked to move: whether it did. A window the drag does not take (one a tiling layout places) stays put until
    /// the next press.
    pub fn started(&mut self, moved: bool) {
        self.left = if moved { Left::Moving } else { Left::Up };
    }

    /// The left button came up: whether a move it started ends.
    pub fn release(&mut self) -> bool {
        self.held = false;
        std::mem::replace(&mut self.left, Left::Up) == Left::Moving
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_held_and_moved_four_pixels_becomes_the_windows_move_from_where_it_went_down() {
        let mut bar = Bar::new();
        bar.button_down();
        bar.press((10.0, 10.0), (110.0, 60.0));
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
        let mut bar = Bar::new();
        bar.button_down();
        bar.press((0.0, 0.0), (0.0, 0.0));
        assert!(bar.motion((9.0, 0.0)).is_some());
        bar.started(false);
        assert_eq!(bar.motion((30.0, 0.0)), None);
        assert!(!bar.release());
    }

    #[test]
    fn a_press_released_before_the_root_said_it_was_on_the_bar_starts_nothing() {
        let mut bar = Bar::new();
        bar.button_down();
        assert!(!bar.release());
        bar.press((0.0, 0.0), (0.0, 0.0));
        assert_eq!(
            bar.motion((50.0, 0.0)),
            None,
            "nothing is held to move with"
        );
    }

    #[test]
    fn a_double_click_is_no_move() {
        let mut bar = Bar::new();
        bar.button_down();
        bar.press((0.0, 0.0), (0.0, 0.0));
        bar.cancel();
        assert_eq!(bar.motion((50.0, 0.0)), None);
        assert!(!bar.release());
    }
}
