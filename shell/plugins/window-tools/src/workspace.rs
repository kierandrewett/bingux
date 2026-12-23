//! The workspace change label's state (`WorkspaceChangeState.qml`).
//!
//! The label names the workspace a person has just changed to. Each change replaces the one before it and restarts the hold, so
//! quick changes never queue labels; a change that arrives with an older sequence than one already taken is dropped. The label is
//! on the output the focused window is on, else the output it last was on, else the first output.

use std::time::Duration;

/// How long the label stays after the last change (`holdDuration`, `WorkspaceChangeState.qml:9`).
pub const HOLD: Duration = Duration::from_millis(1200);

/// A workspace as the label names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Workspace {
    /// The compositor's id for it; never empty.
    pub id: String,
    /// Its place in the list, counted from 1.
    pub number: u32,
    /// What it is called; may be empty.
    pub name: String,
}

impl Workspace {
    /// Whether this names a workspace (`isWorkspace`, `WorkspaceChangeState.qml:19-21`): an id and a number from 1.
    pub fn is_valid(&self) -> bool {
        !self.id.is_empty() && self.number >= 1
    }
}

/// The label that is up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub workspace: Workspace,
    /// The connector of the output it is on.
    pub output: String,
    /// Which hold is running: a timer that was started for an older change must not end the label of a newer one.
    pub generation: u64,
}

/// What the label holds between changes.
#[derive(Debug, Default)]
pub struct State {
    sequence: Option<u64>,
    last_output: Option<String>,
    generation: u64,
    shown: Option<Shown>,
}

impl State {
    pub fn new() -> Self {
        Self::default()
    }

    /// The label that is up, if any.
    pub fn shown(&self) -> Option<&Shown> {
        self.shown.as_ref()
    }

    /// A workspace change (`accept`, `WorkspaceChangeState.qml:41-58`). `focused` is the connector of the output the focused
    /// window is on, `first` the connector of the first output. Returns the label now up, or `None` when the change is dropped:
    /// it names no workspace, or its sequence is older than one already taken.
    pub fn accept(
        &mut self,
        workspace: Workspace,
        sequence: Option<u64>,
        focused: Option<&str>,
        first: Option<&str>,
    ) -> Option<&Shown> {
        if !workspace.is_valid() {
            return None;
        }
        if let (Some(new), Some(old)) = (sequence, self.sequence)
            && new < old
        {
            return None;
        }
        if sequence.is_some() {
            self.sequence = sequence;
        }
        if let Some(focused) = focused {
            self.last_output = Some(focused.to_owned());
        }
        let output = self
            .last_output
            .clone()
            .or_else(|| first.map(str::to_owned))?;
        self.generation += 1;
        self.shown = Some(Shown {
            workspace,
            output,
            generation: self.generation,
        });
        self.shown.as_ref()
    }

    /// The hold of `generation` ran out: the label goes, unless a later change took it over. True when it went.
    pub fn expire(&mut self, generation: u64) -> bool {
        if self
            .shown
            .as_ref()
            .is_some_and(|shown| shown.generation == generation)
        {
            self.shown = None;
            true
        } else {
            false
        }
    }

    /// The label goes now (the plugin stops).
    pub fn clear(&mut self) {
        self.shown = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace(number: u32, name: &str) -> Workspace {
        Workspace {
            id: format!("w{number}"),
            number,
            name: name.to_owned(),
        }
    }

    #[test]
    fn a_change_shows_the_label_and_a_later_one_replaces_it() {
        let mut state = State::new();
        let first = state
            .accept(workspace(2, "Work"), None, Some("DP-1"), Some("DP-1"))
            .cloned()
            .unwrap();
        assert_eq!(first.workspace.name, "Work");
        let second = state
            .accept(workspace(3, "Mail"), None, Some("DP-1"), Some("DP-1"))
            .cloned()
            .unwrap();
        assert_eq!(state.shown(), Some(&second));
        assert_eq!(second.workspace.number, 3);
        assert!(
            second.generation > first.generation,
            "each change restarts the hold"
        );
    }

    #[test]
    fn a_hold_that_a_later_change_took_over_does_not_end_the_label() {
        let mut state = State::new();
        let old = state
            .accept(workspace(1, "One"), None, None, Some("DP-1"))
            .unwrap()
            .generation;
        let new = state
            .accept(workspace(2, "Two"), None, None, Some("DP-1"))
            .unwrap()
            .generation;
        assert!(!state.expire(old));
        assert!(state.shown().is_some());
        assert!(state.expire(new));
        assert!(state.shown().is_none());
        assert!(!state.expire(new), "a hold ends the label once");
    }

    #[test]
    fn a_change_with_an_older_sequence_is_ignored_and_a_newer_or_missing_one_is_not() {
        let mut state = State::new();
        assert!(
            state
                .accept(workspace(2, "Two"), Some(5), None, Some("DP-1"))
                .is_some()
        );
        assert!(
            state
                .accept(workspace(1, "One"), Some(4), None, Some("DP-1"))
                .is_none()
        );
        assert_eq!(state.shown().unwrap().workspace.number, 2);
        assert!(
            state
                .accept(workspace(3, "Three"), Some(5), None, Some("DP-1"))
                .is_some(),
            "an equal sequence is not older"
        );
        assert!(
            state
                .accept(workspace(4, "Four"), None, None, Some("DP-1"))
                .is_some(),
            "a change with no sequence is always taken"
        );
        assert!(
            state
                .accept(workspace(1, "One"), Some(4), None, Some("DP-1"))
                .is_none(),
            "a change with no sequence leaves the one that counts as it was"
        );
    }

    #[test]
    fn a_change_that_names_no_workspace_is_ignored() {
        let mut state = State::new();
        let nothing = Workspace {
            id: String::new(),
            number: 1,
            name: "x".into(),
        };
        assert!(state.accept(nothing, None, None, Some("DP-1")).is_none());
        let zero = Workspace {
            id: "w".into(),
            number: 0,
            name: "x".into(),
        };
        assert!(state.accept(zero, None, None, Some("DP-1")).is_none());
        assert!(state.shown().is_none());
        assert!(
            state
                .accept(workspace(1, ""), None, None, Some("DP-1"))
                .is_some(),
            "a workspace with no name is still a workspace"
        );
    }

    #[test]
    fn the_label_is_on_the_focused_windows_output_else_the_last_one_else_the_first() {
        let mut state = State::new();
        let on = |state: &mut State, focused: Option<&str>| {
            state
                .accept(workspace(1, "One"), None, focused, Some("DP-1"))
                .unwrap()
                .output
                .clone()
        };
        assert_eq!(
            on(&mut state, None),
            "DP-1",
            "no window yet: the first output"
        );
        assert_eq!(on(&mut state, Some("HDMI-A-1")), "HDMI-A-1");
        assert_eq!(
            on(&mut state, None),
            "HDMI-A-1",
            "no window focused: the output it last was on"
        );
        assert_eq!(on(&mut state, Some("DP-2")), "DP-2");
    }

    #[test]
    fn with_no_output_there_is_nowhere_to_show_it() {
        let mut state = State::new();
        assert!(
            state
                .accept(workspace(1, "One"), None, None, None)
                .is_none()
        );
    }
}
