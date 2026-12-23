//! The power options page (`SessionPower.qml`): the list of session actions and the confirmation step behind each.

use std::rc::Rc;

use bingux_ui::desktop::control_row;
use bingux_ui::embed::view::*;
use bingux_ui::prelude::TextStyle;
use bingux_ui::style::{DESK_CAPTION, DESK_HEADING};

use super::{Actions, page_header};
use crate::model::{Manager, Session, SessionAction};

/// The page.
pub fn page(session: &Session, actions: &Rc<dyn Actions>) -> Element {
    let tokens = bingux_ui::surface::tokens_now();
    let back = {
        let actions = Rc::clone(actions);
        Rc::new(move || actions.page(None, false)) as Rc<dyn Fn()>
    };
    let mut column = rect().width(Size::fill()).spacing(12.0).child(page_header(
        "Power options",
        true,
        "Back to Control Centre",
        back,
        None,
    ));
    // The phase of a request the session manager is working on, under the list or the question (`SessionPower.qml:232`).
    let phase = match session.manager {
        Manager::Hosted { phase } if session.busy => {
            Some(DESK_CAPTION.label(&tokens, format!("{phase}…")))
        }
        _ => None,
    };
    // A hosted session's rows stay pressable while a request runs: only the action itself waits (`SessionPower.qml:241-251`).
    let hosted = matches!(session.manager, Manager::Hosted { .. });
    match session.pending {
        None => {
            let mut rows = rect().width(Size::fill()).spacing(4.0);
            let list: &[SessionAction] = if hosted {
                &SessionAction::HOSTED
            } else {
                &SessionAction::ALL
            };
            for &action in list {
                let choose = Rc::clone(actions);
                rows = rows.child(
                    control_row(action.title())
                        .icon(action.icon())
                        .chevron()
                        .enabled(hosted || !session.busy)
                        .on_press(move |()| choose.session_choose(Some(action))),
                );
            }
            column = column.child(rows);
            if let Some(phase) = phase {
                column = column.child(phase);
            }
        }
        Some(action) => {
            let (run, cancel) = (Rc::clone(actions), Rc::clone(actions));
            let heading = TextStyle {
                weight: FontWeight::MEDIUM,
                ..DESK_HEADING
            };
            let mut row = control_row(action.title())
                .icon(action.icon())
                .enabled(!session.busy)
                .on_press(move |()| run.session_run(action));
            if action.destructive() {
                row = row.destructive();
            }
            column = column
                .child(heading.label(&tokens, format!("{}?", action.title())))
                .child(
                    DESK_CAPTION
                        .paragraph(&tokens, action.body())
                        .width(Size::fill()),
                )
                .maybe_child(phase)
                .child(
                    rect().width(Size::fill()).spacing(4.0).child(row).child(
                        control_row("Cancel")
                            .icon("window-close-symbolic")
                            .on_press(move |()| cancel.session_choose(None)),
                    ),
                );
        }
    }
    if !session.error.is_empty() {
        column = column.child(super::failure(session.error.clone()));
    }
    column.into_element()
}
