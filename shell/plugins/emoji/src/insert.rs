//! Typing a choice into the text field that had the keyboard before the card.
//!
//! The card takes the keyboard while it is up, so the app's text field is disabled; closing the card gives the keyboard back, and
//! the app enables the field again. What the picker waits for is the compositor saying so (the seat's `text_input`), and then it
//! asks the compositor to type the emoji into that field (`Seat.commit_text`). It keeps no record of the field: the seat is read
//! each time, and a choice that no field takes within [`WAIT_MS`] is reported and dropped.

use std::cell::RefCell;
use std::rc::Rc;

use crate::surface::Outside;

/// How long a choice waits for a text field to have the keyboard: the app takes it back and enables its field within a few
/// frames, so a field that has not appeared in this long is not coming.
pub const WAIT_MS: u32 = 3000;

/// What a choice that no text field took says to the person: the footer of the card is gone, so it is a notification.
pub const NO_FIELD: &str = "No text field has the keyboard: focus one and choose again.";

/// The emoji that is waiting for a text field, and the way to stop the wait.
struct Waiting {
    text: String,
    stop: Box<dyn FnOnce()>,
}

/// The choice that is waiting for a text field, if there is one.
pub struct Insertion {
    outside: Rc<dyn Outside>,
    waiting: Rc<RefCell<Option<Waiting>>>,
}

impl Insertion {
    /// An insertion that works through `outside`.
    pub fn new(outside: Rc<dyn Outside>) -> Self {
        Self {
            outside,
            waiting: Rc::default(),
        }
    }

    /// Whether a choice is waiting for a text field.
    pub fn is_waiting(&self) -> bool {
        self.waiting.borrow().is_some()
    }

    /// Types `text` into the focused text field, or waits for one to have the keyboard. A choice that was still waiting goes: the
    /// newer one is the person's last word.
    pub fn begin(&self, text: String) {
        self.stop();
        let stop = {
            let (outside, waiting) = (Rc::clone(&self.outside), Rc::clone(&self.waiting));
            self.outside.after(
                WAIT_MS,
                Box::new(move || {
                    if waiting.borrow_mut().take().is_some() {
                        outside.failed(NO_FIELD);
                    }
                }),
            )
        };
        *self.waiting.borrow_mut() = Some(Waiting { text, stop });
        self.field_changed();
    }

    /// The compositor says the focused window's text field changed: a waiting choice is typed when there is one now.
    pub fn field_changed(&self) {
        if !self.outside.text_field() {
            return;
        }
        let Some(Waiting { text, stop }) = self.waiting.borrow_mut().take() else {
            return;
        };
        stop();
        let outside = Rc::clone(&self.outside);
        let refused = {
            let outside = Rc::clone(&outside);
            move |answer: Result<(), String>| {
                if let Err(reason) = answer {
                    outside.failed(&reason_text(&reason));
                }
            }
        };
        if let Err(error) = outside.commit(&text, Box::new(refused)) {
            outside.failed(&format!("The compositor could not type it ({error})."));
        }
    }

    /// Drops a waiting choice, and its wait.
    pub fn stop(&self) {
        if let Some(Waiting { stop, .. }) = self.waiting.borrow_mut().take() {
            stop();
        }
    }
}

/// What the compositor's refusal of `commit_text` says to a person.
fn reason_text(reason: &str) -> String {
    match reason {
        "no-text-input" => NO_FIELD.to_owned(),
        "locked" => "The session is locked.".to_owned(),
        other => format!("The compositor refused it ({other})."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface::Outside;
    use bingux_shell_host::text_input::Caret;
    use std::cell::{Cell, RefCell};

    /// A compositor that has a text field when a test says so, and keeps the timers it was given.
    #[derive(Default)]
    struct Fake {
        field: Cell<bool>,
        typed: RefCell<Vec<String>>,
        answer: RefCell<Option<Result<(), String>>>,
        failed: RefCell<Vec<String>>,
        timers: RefCell<Vec<(u32, Option<Box<dyn FnOnce()>>)>>,
        cancelled: Cell<u32>,
    }

    impl Outside for Rc<Fake> {
        fn chosen(&self, _: &str) {}
        fn caret(&self) -> Option<Caret> {
            None
        }
        fn text_field(&self) -> bool {
            self.field.get()
        }
        fn commit(
            &self,
            text: &str,
            done: Box<dyn FnOnce(Result<(), String>)>,
        ) -> Result<(), String> {
            self.typed.borrow_mut().push(text.to_owned());
            done(self.answer.borrow_mut().take().unwrap_or(Ok(())));
            Ok(())
        }
        fn after(&self, ms: u32, run: Box<dyn FnOnce()>) -> Box<dyn FnOnce()> {
            let at = self.timers.borrow().len();
            self.timers.borrow_mut().push((ms, Some(run)));
            let fake = Rc::clone(self);
            Box::new(move || {
                fake.cancelled.set(fake.cancelled.get() + 1);
                fake.timers.borrow_mut()[at].1 = None;
            })
        }
        fn failed(&self, reason: &str) {
            self.failed.borrow_mut().push(reason.to_owned());
        }
        fn panel(&self, _: bool) {}
        fn warn(&self, _: &str) {}
    }

    fn rig() -> (Rc<Fake>, Insertion) {
        let fake = Rc::new(Fake::default());
        let outside: Rc<dyn Outside> = Rc::new(Rc::clone(&fake));
        (fake, Insertion::new(outside))
    }

    #[test]
    fn a_choice_waits_until_the_compositor_has_a_text_field_and_is_then_typed_once() {
        let (fake, insertion) = rig();
        insertion.begin("😀".to_owned());
        assert!(insertion.is_waiting());
        assert!(fake.typed.borrow().is_empty(), "there is no field yet");
        fake.field.set(true);
        insertion.field_changed();
        assert_eq!(*fake.typed.borrow(), ["😀"]);
        assert!(!insertion.is_waiting());
        assert_eq!(fake.cancelled.get(), 1, "the wait is stopped");
        insertion.field_changed();
        assert_eq!(
            fake.typed.borrow().len(),
            1,
            "a second change types nothing"
        );
        assert!(fake.failed.borrow().is_empty());
    }

    #[test]
    fn a_choice_with_a_field_already_there_is_typed_at_once() {
        let (fake, insertion) = rig();
        fake.field.set(true);
        insertion.begin("👍".to_owned());
        assert_eq!(*fake.typed.borrow(), ["👍"]);
        assert!(!insertion.is_waiting());
    }

    #[test]
    fn a_choice_no_field_takes_in_time_is_reported_and_dropped() {
        let (fake, insertion) = rig();
        insertion.begin("😀".to_owned());
        let (ms, run) = {
            let mut timers = fake.timers.borrow_mut();
            (timers[0].0, timers[0].1.take().expect("a timer"))
        };
        assert_eq!(ms, WAIT_MS);
        run();
        assert_eq!(*fake.failed.borrow(), [NO_FIELD]);
        assert!(!insertion.is_waiting());
        fake.field.set(true);
        insertion.field_changed();
        assert!(
            fake.typed.borrow().is_empty(),
            "the dropped choice is not typed late"
        );
    }

    #[test]
    fn a_newer_choice_replaces_a_waiting_one() {
        let (fake, insertion) = rig();
        insertion.begin("😀".to_owned());
        insertion.begin("😃".to_owned());
        assert_eq!(fake.cancelled.get(), 1, "the first wait is stopped");
        fake.field.set(true);
        insertion.field_changed();
        assert_eq!(*fake.typed.borrow(), ["😃"]);
    }

    #[test]
    fn a_refusal_of_the_compositor_is_reported() {
        let (fake, insertion) = rig();
        *fake.answer.borrow_mut() = Some(Err("locked".to_owned()));
        fake.field.set(true);
        insertion.begin("😀".to_owned());
        assert_eq!(*fake.failed.borrow(), ["The session is locked."]);
    }
}
