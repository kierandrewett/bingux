//! Typing a choice into the text field that had the keyboard before the card.
//!
//! The card takes the keyboard while it is up, so the app's text field is disabled; closing the card gives the keyboard back, and
//! the app enables the field again. What the picker waits for is the compositor saying so (the seat's `text_input` turning true),
//! and then it asks the compositor to type the emoji into that field (`Seat.commit_text`). It keeps no record of the field: the
//! seat is read each time.
//!
//! No clock decides anything. A card opened where there was no field has nothing to type into, which is known when it opens
//! ([`Origin::field`]). A card opened over a field waits for that field to come back, and the wait ends on an event: another
//! window has the keyboard instead of the one that had it ([`Insertion::focus_changed`]), and then the choice is not typed into a
//! window the person did not choose.

use std::cell::RefCell;
use std::rc::Rc;

use crate::surface::Outside;

/// What a choice that no text field took says to the person: the footer of the card is gone, so it is a notification.
pub const NO_FIELD: &str = "No text field has the keyboard: focus one and choose again.";

/// What a choice says when another window has the keyboard by the time the first one could take it back.
pub const WINDOW_CHANGED: &str =
    "Another window took the keyboard: focus the text field and choose again.";

/// What the keyboard had when the card opened, which is the only place a choice may be typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Origin {
    /// Whether the window that had the keyboard had an enabled text field.
    pub field: bool,
    /// The window that had the keyboard, by its node's id.
    pub window: Option<u64>,
}

/// The emoji that is waiting for its text field to come back.
struct Waiting {
    text: String,
    window: Option<u64>,
}

/// The choice that is waiting for a text field, if there is one.
pub struct Insertion {
    outside: Rc<dyn Outside>,
    waiting: RefCell<Option<Waiting>>,
}

impl Insertion {
    /// An insertion that works through `outside`.
    pub fn new(outside: Rc<dyn Outside>) -> Self {
        Self {
            outside,
            waiting: RefCell::new(None),
        }
    }

    /// Whether a choice is waiting for a text field.
    pub fn is_waiting(&self) -> bool {
        self.waiting.borrow().is_some()
    }

    /// Types `text` into the text field the card opened over, or waits for it to have the keyboard again. A choice that was still
    /// waiting goes: the newer one is the person's last word.
    pub fn begin(&self, text: String, origin: Origin) {
        self.stop();
        if !origin.field {
            self.outside.failed(NO_FIELD);
            return;
        }
        *self.waiting.borrow_mut() = Some(Waiting {
            text,
            window: origin.window,
        });
        self.field_changed();
    }

    /// The compositor says the focused window's text field changed: a waiting choice is typed when there is one now, in the window
    /// the card opened over.
    pub fn field_changed(&self) {
        if !self.is_waiting() || !self.outside.text_field() {
            return;
        }
        if self.moved_on() {
            self.drop_for_window();
            return;
        }
        let Some(Waiting { text, .. }) = self.waiting.borrow_mut().take() else {
            return;
        };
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

    /// The compositor says the keyboard moved: a waiting choice is dropped when another window has it, because the window it was
    /// meant for is not coming back. A keyboard that is with no window (the card's own, a moment before it gives it up) changes
    /// nothing.
    pub fn focus_changed(&self) {
        if self.is_waiting() && self.moved_on() {
            self.drop_for_window();
        }
    }

    /// Drops a waiting choice.
    pub fn stop(&self) {
        self.waiting.borrow_mut().take();
    }

    /// Whether a window other than the one the waiting choice is for has the keyboard.
    fn moved_on(&self) -> bool {
        let window = self
            .waiting
            .borrow()
            .as_ref()
            .and_then(|waiting| waiting.window);
        self.outside
            .focused_window()
            .is_some_and(|focused| Some(focused) != window)
    }

    fn drop_for_window(&self) {
        self.stop();
        self.outside.failed(WINDOW_CHANGED);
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

    /// A compositor that has a text field and a focused window when a test says so.
    #[derive(Default)]
    struct Fake {
        field: Cell<bool>,
        window: Cell<Option<u64>>,
        typed: RefCell<Vec<String>>,
        answer: RefCell<Option<Result<(), String>>>,
        failed: RefCell<Vec<String>>,
    }

    impl Outside for Rc<Fake> {
        fn chosen(&self, _: &str) {}
        fn caret(&self) -> Option<Caret> {
            None
        }
        fn text_field(&self) -> bool {
            self.field.get()
        }
        fn focused_window(&self) -> Option<u64> {
            self.window.get()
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
        fn failed(&self, reason: &str) {
            self.failed.borrow_mut().push(reason.to_owned());
        }
        fn panel(&self, _: bool) {}
        fn warn(&self, _: &str) {}
    }

    const EDITOR: u64 = 7;
    const OTHER: u64 = 8;
    const OVER_A_FIELD: Origin = Origin {
        field: true,
        window: Some(EDITOR),
    };

    fn rig() -> (Rc<Fake>, Insertion) {
        let fake = Rc::new(Fake::default());
        let outside: Rc<dyn Outside> = Rc::new(Rc::clone(&fake));
        (fake, Insertion::new(outside))
    }

    #[test]
    fn a_choice_waits_until_the_field_has_the_keyboard_again_and_is_then_typed_once() {
        let (fake, insertion) = rig();
        insertion.begin("😀".to_owned(), OVER_A_FIELD);
        assert!(insertion.is_waiting());
        assert!(
            fake.typed.borrow().is_empty(),
            "the card still has the keyboard"
        );
        // The card gave the keyboard back and the app enabled its field again.
        fake.window.set(Some(EDITOR));
        fake.field.set(true);
        insertion.field_changed();
        assert_eq!(*fake.typed.borrow(), ["😀"]);
        assert!(!insertion.is_waiting());
        insertion.field_changed();
        assert_eq!(
            fake.typed.borrow().len(),
            1,
            "a second change types nothing"
        );
        assert!(fake.failed.borrow().is_empty());
    }

    #[test]
    fn a_choice_with_the_field_already_back_is_typed_at_once() {
        let (fake, insertion) = rig();
        fake.window.set(Some(EDITOR));
        fake.field.set(true);
        insertion.begin("👍".to_owned(), OVER_A_FIELD);
        assert_eq!(*fake.typed.borrow(), ["👍"]);
        assert!(!insertion.is_waiting());
    }

    #[test]
    fn a_card_opened_with_no_field_has_nothing_to_type_into_and_says_so_without_waiting() {
        let (fake, insertion) = rig();
        insertion.begin(
            "😀".to_owned(),
            Origin {
                field: false,
                window: Some(EDITOR),
            },
        );
        assert!(!insertion.is_waiting());
        assert_eq!(*fake.failed.borrow(), [NO_FIELD]);
        fake.window.set(Some(EDITOR));
        fake.field.set(true);
        insertion.field_changed();
        assert!(fake.typed.borrow().is_empty(), "nothing waits to be typed");
    }

    #[test]
    fn another_window_taking_the_keyboard_ends_the_wait_and_the_choice_is_not_typed_there() {
        let (fake, insertion) = rig();
        insertion.begin("😀".to_owned(), OVER_A_FIELD);
        // The card has the keyboard, which no window has: the wait goes on.
        insertion.focus_changed();
        assert!(insertion.is_waiting());
        // Another window gets it, and it has a field of its own.
        fake.window.set(Some(OTHER));
        insertion.focus_changed();
        assert!(!insertion.is_waiting());
        assert_eq!(*fake.failed.borrow(), [WINDOW_CHANGED]);
        fake.field.set(true);
        insertion.field_changed();
        assert!(fake.typed.borrow().is_empty());
        assert_eq!(fake.failed.borrow().len(), 1, "it is said once");
    }

    #[test]
    fn a_field_of_another_window_is_not_typed_into_when_its_field_arrives_before_the_focus_event() {
        let (fake, insertion) = rig();
        insertion.begin("😀".to_owned(), OVER_A_FIELD);
        fake.window.set(Some(OTHER));
        fake.field.set(true);
        insertion.field_changed();
        assert!(fake.typed.borrow().is_empty());
        assert_eq!(*fake.failed.borrow(), [WINDOW_CHANGED]);
        assert!(!insertion.is_waiting());
    }

    #[test]
    fn a_newer_choice_replaces_a_waiting_one() {
        let (fake, insertion) = rig();
        insertion.begin("😀".to_owned(), OVER_A_FIELD);
        insertion.begin("😃".to_owned(), OVER_A_FIELD);
        fake.window.set(Some(EDITOR));
        fake.field.set(true);
        insertion.field_changed();
        assert_eq!(*fake.typed.borrow(), ["😃"]);
    }

    #[test]
    fn a_refusal_of_the_compositor_is_reported() {
        let (fake, insertion) = rig();
        *fake.answer.borrow_mut() = Some(Err("locked".to_owned()));
        fake.window.set(Some(EDITOR));
        fake.field.set(true);
        insertion.begin("😀".to_owned(), OVER_A_FIELD);
        assert_eq!(*fake.failed.borrow(), ["The session is locked."]);
    }
}
