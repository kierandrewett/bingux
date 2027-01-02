//! A field groups the edits of one burst of typing into one undo step, and the burst is measured on the clock the
//! app reads: the window's test clock under a test, not the wall. Two letters typed with no time between them undo
//! together; two letters typed with a pause between them undo one at a time, whatever the machine's speed.

use std::time::Duration;

use freya::prelude::*;
use freya_core::element::ElementExt;

use super::text_field;
use crate::shell::overlays::OverlayHost;
use crate::snapshot::Snapshot;
use crate::style::*;
use crate::surface::use_tokens;
use crate::theme::provide_tokens;
use crate::window::WindowHost;

/// The window root: it provides the tokens the window host reads.
#[derive(PartialEq)]
struct Root;

impl Component for Root {
    fn render(&self) -> impl IntoElement {
        let _ = provide_tokens();
        WindowHost::new(OverlayHost::new(Page))
    }
}

#[derive(PartialEq)]
struct Page;

impl Component for Page {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let value = use_state(|| "hello".to_string());
        rect()
            .tw(&tokens, &[flex_col(), p(S4), w_full(), h_full()])
            .child(text_field(value, |_: String| {}))
    }
}

const FIELD: (f32, f32) = (120.0, 40.0);

/// A window with the field focused and the caret at the end of "hello".
fn focused_field() -> Snapshot {
    let mut shot = Snapshot::new(|| Root.into_element(), (800.0, 600.0));
    shot.settle(Duration::from_millis(300));
    shot.click(FIELD.0, FIELD.1);
    shot.settle(Duration::from_millis(200));
    shot.key(Key::Named(NamedKey::End));
    shot.settle(Duration::from_millis(200));
    shot
}

/// Whether the field shows exactly `value`.
fn shows(shot: &mut Snapshot, value: &str) -> bool {
    !shot
        .runner()
        .find_many(|_, element| (text_of(element)? == value).then_some(()))
        .is_empty()
}

fn text_of(element: &dyn ElementExt) -> Option<String> {
    if let Some(label) = Label::try_downcast(element) {
        return Some(label.text.to_string());
    }
    Paragraph::try_downcast(element).map(|paragraph| {
        paragraph
            .spans
            .iter()
            .map(|span| span.text.to_string())
            .collect()
    })
}

fn undo(shot: &mut Snapshot) {
    shot.key_with(Key::Character("z".to_owned()), Modifiers::CONTROL);
    shot.settle(Duration::from_millis(100));
}

#[test]
fn letters_typed_with_no_time_between_them_undo_together() {
    let mut shot = focused_field();
    shot.key(Key::Character("a".to_owned()));
    shot.key(Key::Character("b".to_owned()));
    shot.settle(Duration::from_millis(100));
    assert!(shows(&mut shot, "helloab"), "both letters typed");
    undo(&mut shot);
    assert!(
        shows(&mut shot, "hello"),
        "one undo took both letters, typed in the same instant"
    );
}

#[test]
fn letters_typed_a_pause_apart_undo_one_at_a_time() {
    let mut shot = focused_field();
    shot.key(Key::Character("a".to_owned()));
    shot.advance(Duration::from_millis(100));
    shot.key(Key::Character("b".to_owned()));
    shot.settle(Duration::from_millis(100));
    assert!(shows(&mut shot, "helloab"), "both letters typed");
    undo(&mut shot);
    assert!(
        shows(&mut shot, "helloa"),
        "the first undo took the second letter only: 100 ms of the test clock passed between them"
    );
    undo(&mut shot);
    assert!(shows(&mut shot, "hello"), "the second took the first");
}
