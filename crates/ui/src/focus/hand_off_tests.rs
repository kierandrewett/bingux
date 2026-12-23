//! A control that is handed the keyboard takes it when it is made, with the ring, and only the control the hand-off names.

use std::time::Duration;

use accesskit::{NodeId, Role};
use freya::prelude::*;

use crate::desktop::{desk_icon_button, desktop_scope};
use crate::focus::provide_focus_hand_off;
use crate::snapshot::Snapshot;
use crate::style::*;
use crate::theme::provide_tokens;

#[derive(PartialEq)]
struct Buttons {
    hand_to: Option<&'static str>,
}

impl Component for Buttons {
    fn render(&self) -> impl IntoElement {
        let tokens = provide_tokens();
        let hand_off = provide_focus_hand_off();
        let hand_to = self.hand_to;
        use_hook(|| {
            if let Some(label) = hand_to {
                hand_off.to(label);
            }
        });
        desktop_scope(
            rect()
                .tw(&tokens, &[flex_row(), gap(S2)])
                .child(desk_icon_button("go-previous-symbolic", "First", |()| {}))
                .child(desk_icon_button("go-next-symbolic", "Second", |()| {}))
                .child(desk_icon_button("go-next-symbolic", "Third", |()| {})),
        )
    }
}

/// The names of the buttons and the name of the one that has focus.
fn focused_button(hand_to: Option<&'static str>) -> (Vec<String>, Option<String>) {
    let mut shot = Snapshot::new(move || Buttons { hand_to }.into(), (300.0, 80.0));
    shot.settle(Duration::from_millis(300));
    let buttons: Vec<(NodeId, String)> = shot.runner().find_many(|_, element| {
        let data = element.accessibility();
        if data.builder.role() != Role::Button {
            return None;
        }
        Some((data.a11y_id?, data.builder.label()?.to_owned()))
    });
    let focus = shot.runner().sync_and_update().focus;
    let names = buttons.iter().map(|(_, name)| name.clone()).collect();
    let focused = buttons
        .into_iter()
        .find(|(id, _)| Some(*id) == Some(focus))
        .map(|(_, name)| name);
    (names, focused)
}

#[test]
fn the_control_the_hand_off_names_takes_focus_when_it_is_made() {
    let (names, focused) = focused_button(Some("Second"));
    assert_eq!(names, ["First", "Second", "Third"]);
    assert_eq!(focused.as_deref(), Some("Second"));
}

#[test]
fn without_a_hand_off_no_button_takes_focus() {
    let (_, focused) = focused_button(None);
    assert_eq!(focused, None);
}

#[test]
fn a_name_nothing_has_is_taken_by_no_one() {
    let (_, focused) = focused_button(Some("Fourth"));
    assert_eq!(focused, None);
}
