//! What the capture tool is doing, and what its shortcut does about it: `CaptureTool.qml:44,62,165-193,436-497`.

/// The tool's phase (`state`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Nothing.
    Idle,
    /// Asked to open; the picture of the desktop is being taken.
    Preparing,
    /// The selector is up.
    Selecting,
    /// Counting down to the capture.
    Countdown,
    /// The recorder is starting.
    Starting,
    /// A recording runs.
    Recording,
    /// The recording is being written out.
    Finalizing,
    /// A capture was saved.
    Saved,
    /// Something went wrong.
    Error,
}

impl State {
    /// `busy`: a capture is under way.
    pub fn busy(self) -> bool {
        matches!(
            self,
            Self::Countdown | Self::Starting | Self::Recording | Self::Finalizing
        )
    }
}

/// What the shortcut does (`open`): the same key stops, cancels, closes or opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// Stop the recording and save it.
    Stop,
    /// Cancel the capture that is under way.
    Cancel,
    /// Close the selector.
    Close,
    /// Open the selector.
    Open,
}

/// What a press of the shortcut does in `state` with the selector `opened` or not.
pub fn shortcut(state: State, opened: bool) -> Press {
    match state {
        State::Recording => Press::Stop,
        _ if state.busy() => Press::Cancel,
        _ if opened || state == State::Preparing => Press::Close,
        _ => Press::Open,
    }
}

/// Which page Escape leaves (`backOrClose`): the settings go back to the toolbar, the toolbar closes.
pub fn escape(options_open: bool) -> Escape {
    if options_open {
        Escape::BackToToolbar
    } else {
        Escape::Close
    }
}

/// What Escape does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Escape {
    /// From the settings page to the toolbar.
    BackToToolbar,
    /// Close the selector.
    Close,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shortcut_stops_a_recording_cancels_a_countdown_and_toggles_the_selector() {
        assert_eq!(shortcut(State::Recording, false), Press::Stop);
        for busy in [State::Countdown, State::Starting, State::Finalizing] {
            assert_eq!(shortcut(busy, false), Press::Cancel);
        }
        assert_eq!(shortcut(State::Selecting, true), Press::Close);
        assert_eq!(shortcut(State::Preparing, false), Press::Close);
        for idle in [State::Idle, State::Saved, State::Error] {
            assert_eq!(shortcut(idle, false), Press::Open);
        }
    }

    #[test]
    fn escape_goes_back_one_level() {
        assert_eq!(escape(true), Escape::BackToToolbar);
        assert_eq!(escape(false), Escape::Close);
    }
}
