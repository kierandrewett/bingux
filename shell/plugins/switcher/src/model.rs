//! The switcher's session: which windows it lists and which one is chosen.
//!
//! The list is the focus history, most recently focused first. A forward start chooses the window used before the current
//! one: the second of the list when the first has the keyboard, else (nothing has it, a shell popup holds it) the first, which
//! is the window used last. A backward start chooses the oldest. Later steps wrap. While the session is open the list loses
//! windows that closed, and the choice stays on its window.

/// Puts the window the switcher just focused first in `history` and marks it focused, until the compositor's own history says so.
///
/// Focusing a window takes a round trip through the compositor: for a moment the old window is still first and nothing has the
/// keyboard, so a quick second tap would take the window just left for the one used last and go nowhere. Returns the history to
/// use, and whether the compositor has not yet caught up (`switched` is still to be kept): it has when the window is first and
/// focused, or when some other window has the keyboard (the user moved on), or when the window is gone.
pub fn after_switch(mut history: Vec<Window>, switched: Option<u64>) -> (Vec<Window>, bool) {
    let Some(id) = switched else {
        return (history, false);
    };
    let Some(at) = history.iter().position(|window| window.id == id) else {
        return (history, false);
    };
    if history
        .iter()
        .any(|window| window.focused && window.id != id)
        || (at == 0 && history[0].focused)
    {
        return (history, false);
    }
    let mut window = history.remove(at);
    window.focused = true;
    history.insert(0, window);
    (history, true)
}

/// A window the switcher can list.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    /// The window's node in the compositor's tree.
    pub id: u64,
    /// Its title, possibly empty.
    pub title: String,
    /// Its application id, possibly empty.
    pub app_id: String,
    /// Its width and height in logical pixels; 0 when it reports none.
    pub size: (f32, f32),
    /// Whether it has the keyboard.
    pub focused: bool,
}

/// An open switcher.
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    windows: Vec<Window>,
    selected: usize,
}

impl Session {
    /// A session over `history` (most recently focused first). A forward start chooses the window used before the current one:
    /// the second when the first has the keyboard, the first when no listed window has it. A backward start chooses the last.
    /// `None` when there is no window.
    pub fn start(history: Vec<Window>, backwards: bool) -> Option<Self> {
        let first = history.first()?;
        let selected = if backwards {
            history.len() - 1
        } else if first.focused && history.len() > 1 {
            1
        } else {
            0
        };
        Some(Self {
            windows: history,
            selected,
        })
    }

    /// The listed windows, in order.
    pub fn windows(&self) -> &[Window] {
        &self.windows
    }

    /// The chosen index.
    pub fn selected(&self) -> usize {
        self.selected
    }

    /// The chosen window.
    pub fn selected_window(&self) -> Option<&Window> {
        self.windows.get(self.selected)
    }

    /// Moves the choice one place, wrapping at both ends.
    pub fn step(&mut self, backwards: bool) {
        let count = self.windows.len();
        if count == 0 {
            return;
        }
        self.selected = if backwards {
            (self.selected + count - 1) % count
        } else {
            (self.selected + 1) % count
        };
    }

    /// Chooses `index`, when there is one.
    pub fn select(&mut self, index: usize) {
        if index < self.windows.len() {
            self.selected = index;
        }
    }

    /// Takes in the windows that are there now: a listed window that is gone leaves, one that stays takes its new title and
    /// size, and the choice stays on its window, or on the nearest place when that window left. Returns whether any window is
    /// left.
    pub fn refresh(&mut self, live: &[Window]) -> bool {
        let chosen = self.selected_window().map(|window| window.id);
        self.windows = self
            .windows
            .iter()
            .filter_map(|window| live.iter().find(|next| next.id == window.id).cloned())
            .collect();
        self.selected = chosen
            .and_then(|id| self.windows.iter().position(|window| window.id == id))
            .unwrap_or_else(|| self.selected.min(self.windows.len().saturating_sub(1)));
        !self.windows.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: u64) -> Window {
        Window {
            id,
            title: format!("w{id}"),
            app_id: String::new(),
            size: (800.0, 600.0),
            focused: id == 1,
        }
    }

    fn history(count: u64) -> Vec<Window> {
        (1..=count).map(window).collect()
    }

    #[test]
    fn a_forward_start_chooses_the_window_used_before_this_one() {
        let session = Session::start(history(4), false).unwrap();
        assert_eq!(session.selected(), 1);
        assert_eq!(session.selected_window().unwrap().id, 2);
    }

    #[test]
    fn a_backward_start_chooses_the_oldest() {
        assert_eq!(Session::start(history(4), true).unwrap().selected(), 3);
    }

    #[test]
    fn one_window_is_chosen_whichever_way() {
        assert_eq!(Session::start(history(1), false).unwrap().selected(), 0);
        assert_eq!(Session::start(history(1), true).unwrap().selected(), 0);
    }

    /// A shell popup holds the keyboard: no window is focused, so the window used last is the one the first step goes to,
    /// not the one before it.
    #[test]
    fn with_no_focused_window_a_forward_start_chooses_the_window_used_last() {
        let mut unfocused = history(3);
        unfocused[0].focused = false;
        let session = Session::start(unfocused.clone(), false).unwrap();
        assert_eq!(session.selected_window().unwrap().id, 1);
        assert_eq!(
            Session::start(unfocused, true).unwrap().selected(),
            2,
            "a backward start still chooses the oldest"
        );
    }

    #[test]
    fn a_window_just_switched_to_is_first_and_focused_until_the_compositor_agrees() {
        // The old window is still first and nothing has the keyboard: the window switched to leads.
        let mut lagging = history(3);
        lagging[0].focused = false;
        let (order, keep) = after_switch(lagging, Some(3));
        assert!(keep);
        assert_eq!(order.iter().map(|w| w.id).collect::<Vec<_>>(), [3, 1, 2]);
        assert!(order[0].focused);
        assert_eq!(
            Session::start(order, false)
                .unwrap()
                .selected_window()
                .unwrap()
                .id,
            1
        );
        // The compositor caught up.
        let (order, keep) = after_switch(history(3), Some(1));
        assert!(!keep);
        assert_eq!(order, history(3));
        // The user focused another window meanwhile.
        let (order, keep) = after_switch(history(3), Some(3));
        assert!(!keep);
        assert_eq!(order, history(3));
        // A window that is gone, or none switched to.
        assert!(!after_switch(history(3), Some(9)).1);
        assert!(!after_switch(history(3), None).1);
    }

    #[test]
    fn no_window_is_no_session() {
        assert!(Session::start(Vec::new(), false).is_none());
    }

    #[test]
    fn steps_wrap_both_ways() {
        let mut session = Session::start(history(3), false).unwrap();
        session.step(false);
        assert_eq!(session.selected(), 2);
        session.step(false);
        assert_eq!(session.selected(), 0);
        session.step(true);
        assert_eq!(session.selected(), 2);
    }

    #[test]
    fn a_window_that_closes_leaves_and_the_choice_stays_on_its_window() {
        let mut session = Session::start(history(4), false).unwrap();
        session.step(false);
        assert_eq!(session.selected_window().unwrap().id, 3);
        assert!(session.refresh(&[window(1), window(3), window(4)]));
        assert_eq!(session.selected_window().unwrap().id, 3);
        assert_eq!(session.windows().len(), 3);
    }

    #[test]
    fn the_choice_moves_to_the_nearest_place_when_its_window_closes() {
        let mut session = Session::start(history(3), true).unwrap();
        assert_eq!(session.selected_window().unwrap().id, 3);
        assert!(session.refresh(&[window(1), window(2)]));
        assert_eq!(session.selected(), 1);
    }

    #[test]
    fn a_session_with_no_window_left_says_so() {
        let mut session = Session::start(history(2), false).unwrap();
        assert!(!session.refresh(&[]));
    }

    #[test]
    fn a_listed_window_takes_its_new_title() {
        let mut session = Session::start(history(2), false).unwrap();
        let mut renamed = window(2);
        renamed.title = "new".to_owned();
        session.refresh(&[window(1), renamed]);
        assert_eq!(session.windows()[1].title, "new");
    }

    #[test]
    fn selecting_past_the_end_changes_nothing() {
        let mut session = Session::start(history(2), false).unwrap();
        session.select(5);
        assert_eq!(session.selected(), 1);
        session.select(0);
        assert_eq!(session.selected(), 0);
    }
}
