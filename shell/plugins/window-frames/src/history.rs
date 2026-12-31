//! The states a window went through, as its frame saw them: what `window-frames::history` lists. A motion (a maximise grows through
//! its widths, a minimise ends in its flag) is read from the list after it has ended, every step of it in order, and not from the
//! states a poll of `window-frames::status` happened to land on, which a busy machine decides.

use std::collections::VecDeque;
use std::time::{SystemTime, UNIX_EPOCH};

/// The most states a frame keeps; the oldest go first.
pub const MOST: usize = 256;

/// What a window was when one of the properties a frame follows changed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seen {
    pub width: f64,
    pub height: f64,
    pub maximised: bool,
    pub minimised: bool,
}

/// The states one window went through, oldest first, each with the time it was first seen.
#[derive(Clone, Debug, Default)]
pub struct History {
    states: VecDeque<(u64, Seen)>,
}

impl History {
    /// Notes `seen` at `at`, in milliseconds since the Unix epoch, unless it is the state noted last.
    pub fn note(&mut self, at: u64, seen: Seen) {
        if self.states.back().is_some_and(|(_, last)| *last == seen) {
            return;
        }
        if self.states.len() == MOST {
            self.states.pop_front();
        }
        self.states.push_back((at, seen));
    }

    /// The states, oldest first, each with the time it was first seen.
    pub fn states(&self) -> impl Iterator<Item = &(u64, Seen)> {
        self.states.iter()
    }
}

/// Now, in milliseconds since the Unix epoch.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}
