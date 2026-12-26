//! The windows the dock groups, and what a click or the wheel does to a group's windows (`Dock.qml:1658-1763`).
//!
//! Windows come from the compositor's tree. A window is a [`Window`] the plugin read from it; the dock keeps the history the QML
//! kept: which windows had the focus, which were minimised and the window a group last gave up, so a click on an app that has the
//! focus minimises it and the next click brings back the window it took away, not another one.

use std::collections::BTreeMap;

/// A window's identity: the compositor's node number of it (`window.id`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WindowId(pub u64);

/// What the dock reads of a window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Window {
    pub id: WindowId,
    /// `gnoblin-` and sixteen hex digits: the name the window has on the foreign toplevel list, which an external program pairs
    /// it by.
    pub toplevel_id: String,
    pub app_id: String,
    pub title: String,
    /// It has the keyboard (`activated` of a foreign toplevel).
    pub focused: bool,
    pub minimised: bool,
    /// A dialog or another child of a window: the dock leaves it out.
    pub child: bool,
}

impl Window {
    /// Whether the window is the one in front: it has the keyboard and it is on screen. A minimised window is never in front, whatever
    /// the keyboard says: the dock's dots and plates show the window a person is looking at, and a minimised one is not on screen
    /// (`design/surfaces/dock.md`, "A minimised window").
    pub fn in_front(&self) -> bool {
        self.focused && !self.minimised
    }
}

/// What the dock does to a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// Raise it and give it the keyboard.
    Activate(WindowId),
    /// Minimise it, or bring it back.
    Minimise(WindowId, bool),
    /// Maximise it, or put it back.
    Maximise(WindowId, bool),
    /// Make it fill the output, or put it back.
    Fullscreen(WindowId, bool),
    /// Move it to the workspace at this place in the compositor's list.
    MoveToWorkspace(WindowId, usize),
    Close(WindowId),
}

/// The windows and the history of what was done to them.
#[derive(Clone, Debug, Default)]
pub struct Tracker {
    windows: BTreeMap<WindowId, Window>,
    /// The windows that had the focus, newest first.
    focus_history: Vec<WindowId>,
    /// The window that had the focus last, kept while a menu of the shell takes the focus away for a moment.
    last_active: Option<WindowId>,
    /// The windows minimised, newest first, across every app.
    minimised_history: Vec<WindowId>,
    /// The window a group last minimised, by group id.
    restore_targets: BTreeMap<String, WindowId>,
}

impl Tracker {
    pub fn window(&self, id: WindowId) -> Option<&Window> {
        self.windows.get(&id)
    }

    pub fn windows(&self) -> impl Iterator<Item = &Window> {
        self.windows.values()
    }

    /// The window that has the keyboard (`ToplevelManager.activeToplevel`).
    pub fn active_toplevel(&self) -> Option<WindowId> {
        self.windows
            .values()
            .find(|window| window.focused)
            .map(|window| window.id)
    }

    /// The window that had the keyboard last, kept while a menu takes it for a moment.
    pub fn last_active(&self) -> Option<WindowId> {
        self.last_active
    }

    /// Takes the compositor's current windows: records focus and minimise changes in the histories and forgets the windows that
    /// went (`Dock.qml:2496-2511`).
    pub fn update(&mut self, now: Vec<Window>) {
        let before = std::mem::take(&mut self.windows);
        self.windows = now.into_iter().map(|window| (window.id, window)).collect();
        let live = |id: &WindowId, windows: &BTreeMap<WindowId, Window>| windows.contains_key(id);
        self.focus_history.retain(|id| live(id, &self.windows));
        self.minimised_history.retain(|id| live(id, &self.windows));
        self.restore_targets.retain(|_, id| live(id, &self.windows));
        if self.last_active.is_some_and(|id| !live(&id, &self.windows)) {
            self.last_active = None;
        }
        for (id, window) in &self.windows {
            let was = before.get(id);
            if window.minimised != was.is_some_and(|was| was.minimised) {
                if window.minimised {
                    // A window the dock minimised is in the history already, in the order it chose.
                    if !self.minimised_history.contains(id) {
                        self.minimised_history.insert(0, *id);
                    }
                } else {
                    self.minimised_history.retain(|other| other != id);
                }
            }
        }
        if let Some(active) = self.active_toplevel() {
            if before.get(&active).is_none_or(|was| !was.focused) {
                self.focus_history.retain(|other| *other != active);
                self.focus_history.insert(0, active);
            }
            self.last_active = Some(active);
        }
    }

    fn in_group(group: &[WindowId], id: WindowId) -> bool {
        group.contains(&id)
    }

    /// The group's window that has the focus and is not minimised (`activeWindow`). The compositor's focus wins over each window's
    /// own state, which can arrive in a separate update; with no focus at all the last window that had it counts, so a click that
    /// briefly cleared the focus still minimises instead of restoring another window.
    pub fn active_window(&self, group: &[WindowId]) -> Option<WindowId> {
        if let Some(focused) = self.active_toplevel() {
            let window = self.windows.get(&focused)?;
            return (!window.minimised && Self::in_group(group, focused)).then_some(focused);
        }
        let previous = self.last_active?;
        let window = self.windows.get(&previous)?;
        (!window.minimised && Self::in_group(group, previous)).then_some(previous)
    }

    /// The window a click goes to: the active one, else the one of the group that had the focus last, else its first.
    pub fn preferred_window(&self, group: &[WindowId]) -> Option<WindowId> {
        self.active_window(group)
            .or_else(|| {
                self.focus_history
                    .iter()
                    .copied()
                    .find(|id| Self::in_group(group, *id))
            })
            .or_else(|| group.first().copied())
    }

    /// The window of the group minimised last, else any minimised window of it.
    pub fn last_minimised(&self, group: &[WindowId]) -> Option<WindowId> {
        let minimised = |id: &WindowId| self.windows.get(id).is_some_and(|window| window.minimised);
        self.minimised_history
            .iter()
            .copied()
            .find(|id| minimised(id) && Self::in_group(group, *id))
            .or_else(|| group.iter().copied().find(minimised))
    }

    /// A click on an app's tile (`toggleGroup`). `None` when the group has no window: the caller launches it.
    pub fn toggle(&mut self, group_id: &str, group: &[WindowId]) -> Option<Vec<Act>> {
        if group.is_empty() {
            return None;
        }
        let mut acts = Vec::new();
        if let Some(active) = self.active_window(group) {
            self.restore_targets.insert(group_id.to_owned(), active);
            // Recorded now as well as when the compositor reports it: a second click or a wheel turn can arrive first, and must
            // restore this window.
            // The others go first, so minimising the focused window cannot show another one of this app. They are put in the
            // history before the active window, which is put in front of them: the active window comes back first.
            for id in group.iter().filter(|id| **id != active) {
                acts.push(Act::Minimise(*id, true));
                self.minimised_history.retain(|other| other != id);
                self.minimised_history.insert(0, *id);
            }
            self.minimised_history.retain(|id| *id != active);
            self.minimised_history.insert(0, active);
            acts.push(Act::Minimise(active, true));
            return Some(acts);
        }
        // Nothing active: the window minimised last comes back, ahead of the focus history.
        if let Some(minimised) = self.last_minimised(group) {
            self.restore_targets.remove(group_id);
            self.minimised_history.retain(|id| *id != minimised);
            return Some(vec![
                Act::Minimise(minimised, false),
                Act::Activate(minimised),
            ]);
        }
        // The focus may be clear while a surface of the shell has the pointer: the old fallback for that.
        let remembered = self
            .restore_targets
            .get(group_id)
            .copied()
            .filter(|id| Self::in_group(group, *id));
        let window = remembered.or_else(|| self.preferred_window(group))?;
        self.restore_targets.remove(group_id);
        Some(vec![Act::Minimise(window, false), Act::Activate(window)])
    }

    /// The wheel over an app's tile (`cycleGroup`): a minimised window comes back first. A background app shows its remembered
    /// window first; only a focused app moves on to its next one. `delta > 0` goes to the previous window.
    pub fn cycle(&mut self, group: &[WindowId], delta: f64) -> Vec<Act> {
        if group.is_empty() {
            return Vec::new();
        }
        if let Some(minimised) = self.last_minimised(group) {
            self.minimised_history.retain(|id| *id != minimised);
            return vec![Act::Minimise(minimised, false), Act::Activate(minimised)];
        }
        let active = self
            .active_toplevel()
            .and_then(|id| group.iter().position(|window| *window == id));
        let next = match active {
            None => self.preferred_window(group),
            Some(index) => {
                let step = if delta > 0.0 { group.len() - 1 } else { 1 };
                Some(group[(index + step) % group.len()])
            }
        };
        next.map(|id| vec![Act::Minimise(id, false), Act::Activate(id)])
            .unwrap_or_default()
    }

    /// The click of the `focus` setting: the preferred window, unminimised and activated; `None` when the group has none.
    pub fn focus(&self, group: &[WindowId]) -> Option<Vec<Act>> {
        let id = self.preferred_window(group)?;
        Some(vec![Act::Minimise(id, false), Act::Activate(id)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: u64, focused: bool, minimised: bool) -> Window {
        Window {
            id: WindowId(id),
            app_id: "app".to_owned(),
            focused,
            minimised,
            ..Window::default()
        }
    }

    fn ids(list: &[u64]) -> Vec<WindowId> {
        list.iter().map(|id| WindowId(*id)).collect()
    }

    #[test]
    fn a_click_on_an_app_with_the_focus_minimises_the_others_first_and_remembers_the_window() {
        let mut tracker = Tracker::default();
        tracker.update(vec![window(1, false, false), window(2, true, false)]);
        let acts = tracker.toggle("app", &ids(&[1, 2])).expect("windows");
        assert_eq!(
            acts,
            [
                Act::Minimise(WindowId(1), true),
                Act::Minimise(WindowId(2), true)
            ]
        );
        // The windows are minimised; the next click brings back the one minimised last.
        tracker.update(vec![window(1, false, true), window(2, false, true)]);
        let acts = tracker.toggle("app", &ids(&[1, 2])).expect("windows");
        assert_eq!(
            acts,
            [
                Act::Minimise(WindowId(2), false),
                Act::Activate(WindowId(2))
            ]
        );
    }

    #[test]
    fn a_click_on_a_group_with_no_window_is_the_callers_launch() {
        let mut tracker = Tracker::default();
        assert_eq!(tracker.toggle("app", &[]), None);
    }

    #[test]
    fn a_click_with_nothing_active_activates_the_window_that_had_the_focus_last() {
        let mut tracker = Tracker::default();
        tracker.update(vec![window(1, true, false), window(2, false, false)]);
        tracker.update(vec![window(1, false, false), window(2, true, false)]);
        // Something outside the app has the focus now.
        let mut other = window(3, true, false);
        other.app_id = "other".to_owned();
        tracker.update(vec![
            window(1, false, false),
            window(2, false, false),
            other,
        ]);
        let acts = tracker.toggle("app", &ids(&[1, 2])).expect("windows");
        assert_eq!(
            acts,
            [
                Act::Minimise(WindowId(2), false),
                Act::Activate(WindowId(2))
            ]
        );
    }

    #[test]
    fn with_the_focus_briefly_clear_the_last_active_window_still_counts_as_active() {
        let mut tracker = Tracker::default();
        tracker.update(vec![window(1, true, false)]);
        tracker.update(vec![window(1, false, false)]);
        assert_eq!(tracker.active_window(&ids(&[1])), Some(WindowId(1)));
    }

    #[test]
    fn the_wheel_brings_back_a_minimised_window_before_it_moves_on() {
        let mut tracker = Tracker::default();
        tracker.update(vec![window(1, false, true), window(2, true, false)]);
        let acts = tracker.cycle(&ids(&[1, 2]), 1.0);
        assert_eq!(
            acts,
            [
                Act::Minimise(WindowId(1), false),
                Act::Activate(WindowId(1))
            ]
        );
    }

    #[test]
    fn the_wheel_moves_to_the_next_window_and_the_other_way_with_the_opposite_sign() {
        let mut tracker = Tracker::default();
        tracker.update(vec![
            window(1, false, false),
            window(2, true, false),
            window(3, false, false),
        ]);
        let group = ids(&[1, 2, 3]);
        assert_eq!(
            tracker.cycle(&group, -1.0),
            [
                Act::Minimise(WindowId(3), false),
                Act::Activate(WindowId(3))
            ]
        );
        assert_eq!(
            tracker.cycle(&group, 1.0),
            [
                Act::Minimise(WindowId(1), false),
                Act::Activate(WindowId(1))
            ]
        );
    }

    #[test]
    fn the_wheel_on_a_background_app_shows_its_remembered_window() {
        let mut tracker = Tracker::default();
        let mut other = window(9, true, false);
        other.app_id = "other".to_owned();
        tracker.update(vec![window(1, true, false), window(2, false, false)]);
        tracker.update(vec![
            window(1, false, false),
            window(2, false, false),
            other,
        ]);
        assert_eq!(
            tracker.cycle(&ids(&[1, 2]), -1.0),
            [
                Act::Minimise(WindowId(1), false),
                Act::Activate(WindowId(1))
            ]
        );
    }

    #[test]
    fn a_window_that_closes_leaves_every_history() {
        let mut tracker = Tracker::default();
        tracker.update(vec![window(1, true, false), window(2, false, true)]);
        tracker.toggle("app", &ids(&[1, 2]));
        tracker.update(vec![window(2, false, true)]);
        assert_eq!(tracker.last_minimised(&ids(&[2])), Some(WindowId(2)));
        assert_eq!(tracker.last_minimised(&ids(&[1])), None);
        assert_eq!(tracker.active_toplevel(), None);
    }
}
