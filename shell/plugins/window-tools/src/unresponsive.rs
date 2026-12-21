//! Which not-responding window the dialog is about (`NotRespondingDialog.qml:7-61`).
//!
//! A window the compositor marks unresponsive joins the list. The dialog shows the first one the user has not chosen to wait for.
//! "Wait" (and Escape) puts the window in the waiting set until it answers a ping again or closes, which clears it, so a window that
//! recovers and hangs again asks again. The order is the order of the windows' ids, as an object keyed by numbers has it in
//! script.

use std::collections::{BTreeMap, BTreeSet};

/// A window that does not answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hung {
    pub id: u64,
    pub title: String,
    pub app_id: String,
}

impl Hung {
    /// The name the dialog uses: the window's title, else its application id, else "This application" (`:15`).
    pub fn name(&self) -> String {
        [self.title.as_str(), self.app_id.as_str()]
            .into_iter()
            .find(|name| !name.is_empty())
            .unwrap_or("This application")
            .to_owned()
    }

    /// The dialog's title: the name between typographic quotes (`:79`).
    pub fn heading(&self) -> String {
        format!("\u{201c}{}\u{201d} is not responding", self.name())
    }
}

/// The windows that do not answer, and the ones the user waits for.
#[derive(Debug, Default)]
pub struct Queue {
    hung: BTreeMap<u64, Hung>,
    waiting: BTreeSet<u64>,
    current: Option<u64>,
}

impl Queue {
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes in what is known of a window: it joins the list while it does not answer, and leaves it, with its waiting, when it
    /// does.
    pub fn update(&mut self, window: Hung, unresponsive: bool) {
        if unresponsive {
            self.hung.insert(window.id, window);
        } else {
            self.hung.remove(&window.id);
            self.waiting.remove(&window.id);
        }
        self.pick();
    }

    /// A window closed.
    pub fn remove(&mut self, id: u64) {
        self.hung.remove(&id);
        self.waiting.remove(&id);
        self.pick();
    }

    /// "Wait": the window on show is left alone until it answers or closes, and the next one, if any, comes up.
    pub fn wait(&mut self) {
        if let Some(id) = self.current {
            self.waiting.insert(id);
        }
        self.pick();
    }

    /// The window the dialog is about.
    pub fn current(&self) -> Option<&Hung> {
        self.current.and_then(|id| self.hung.get(&id))
    }

    fn pick(&mut self) {
        self.current = self
            .hung
            .keys()
            .copied()
            .find(|id| !self.waiting.contains(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hung(id: u64, title: &str, app_id: &str) -> Hung {
        Hung {
            id,
            title: title.to_owned(),
            app_id: app_id.to_owned(),
        }
    }

    #[test]
    fn a_window_that_hangs_is_the_one_on_show() {
        let mut queue = Queue::new();
        queue.update(hung(4, "Notes", "notes"), true);
        assert_eq!(queue.current().unwrap().id, 4);
    }

    #[test]
    fn waiting_moves_on_to_the_next_window_and_back_to_none() {
        let mut queue = Queue::new();
        queue.update(hung(9, "B", ""), true);
        queue.update(hung(4, "A", ""), true);
        assert_eq!(queue.current().unwrap().id, 4, "the lower id first");
        queue.wait();
        assert_eq!(queue.current().unwrap().id, 9);
        queue.wait();
        assert!(queue.current().is_none());
    }

    #[test]
    fn a_window_that_answers_again_is_asked_about_again_if_it_hangs() {
        let mut queue = Queue::new();
        queue.update(hung(4, "A", ""), true);
        queue.wait();
        assert!(queue.current().is_none());
        queue.update(hung(4, "A", ""), false);
        queue.update(hung(4, "A", ""), true);
        assert_eq!(queue.current().unwrap().id, 4);
    }

    #[test]
    fn a_window_that_closes_leaves_and_the_next_comes_up() {
        let mut queue = Queue::new();
        queue.update(hung(4, "A", ""), true);
        queue.update(hung(9, "B", ""), true);
        queue.remove(4);
        assert_eq!(queue.current().unwrap().id, 9);
        queue.remove(9);
        assert!(queue.current().is_none());
    }

    #[test]
    fn the_heading_uses_the_title_then_the_app_id_then_a_default() {
        assert_eq!(
            hung(1, "Notes", "n").heading(),
            "\u{201c}Notes\u{201d} is not responding"
        );
        assert_eq!(
            hung(1, "", "org.notes").heading(),
            "\u{201c}org.notes\u{201d} is not responding"
        );
        assert_eq!(
            hung(1, "", "").heading(),
            "\u{201c}This application\u{201d} is not responding"
        );
    }

    #[test]
    fn waiting_with_nothing_on_show_does_nothing() {
        let mut queue = Queue::new();
        queue.wait();
        assert!(queue.current().is_none());
    }
}
