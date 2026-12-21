//! The metrics popup's Services page (`ServicesPanel.qml`): the title and the User and System switch, the table of units
//! ([`super::process_table`]), and the confirmation or the error of the last action. A list that could not be read is a message
//! in the table's place, with Try again.

use std::rc::Rc;

use bingux_ui::embed::view::*;
use bingux_ui::icons::Icon;
use bingux_ui::prelude::{menu_item, segmented, use_tokens};
use bingux_ui::style::{
    Align, DESK_CAPTION, DESK_HEADING, DESK_TEXT, DeskPaint, S3, Tw, flex_col, flex_row, gap, items, w_full,
};
use bingux_ui::typography::TextStyle;

use super::process_table::ProcessTable;
use super::{Ctx, ServicesCommand};
use crate::records::{Mode, Record};
use crate::services::{Action, Scope};

/// The page's root.
#[derive(Clone, PartialEq)]
pub struct ServicesPage {
    pub ctx: Ctx,
}

impl Component for ServicesPage {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let view = self.ctx.model().services.read().clone();
        let actions = Rc::clone(self.ctx.actions());
        let records: Rc<Vec<Record>> = Rc::new(
            view.units
                .iter()
                .map(|unit| Record {
                    key: unit.unit.clone(),
                    name: unit.unit.clone(),
                    description: unit.description.clone(),
                    state: unit.state.clone(),
                    ..Record::default()
                })
                .collect(),
        );
        let scope = {
            let choose = Rc::clone(&actions);
            segmented(
                [Scope::User, Scope::System]
                    .into_iter()
                    .map(|scope| (scope.name().to_owned(), scope.name().to_owned()))
                    .collect(),
                view.scope.name(),
                move |name: String| {
                    let scope = if name == "System" {
                        Scope::System
                    } else {
                        Scope::User
                    };
                    choose.services(ServicesCommand::Scope(scope));
                },
            )
        };
        let heading = rect()
            .tw(&tokens, &[flex_row(), items(Align::Center), w_full()])
            .child(
                rect()
                    .width(Size::flex(1.0))
                    .child(DESK_HEADING.label(&tokens, "Services")),
            )
            .child(scope);
        let status = |text: &str, paint: DeskPaint| {
            TextStyle {
                ink: bingux_ui::typography::Ink::Desk(paint),
                ..DESK_TEXT
            }
            .label(&tokens, text.to_owned())
            .into_element()
        };
        let menu_actions = Rc::clone(&actions);
        let menu: super::process_table::MenuFn = Rc::new(move |units: &[String]| {
            [Action::Start, Action::Stop, Action::Restart]
                .into_iter()
                .map(|action| {
                    let (act, units) = (Rc::clone(&menu_actions), units.to_vec());
                    let (label, icon) = match action {
                        Action::Start => ("Start", Icon::MediaPlaybackStart),
                        Action::Stop => ("Stop", Icon::MediaPlaybackStop),
                        Action::Restart => ("Restart", Icon::Refresh),
                    };
                    menu_item(label, move |()| {
                        act.services(ServicesCommand::Act(action, units.clone()));
                    })
                    .icon(icon)
                })
                .collect()
        });
        let body: Element = if view.read_failed {
            let retry = Rc::clone(&actions);
            rect()
                .tw(&tokens, &[flex_col(), gap(S3), items(Align::Center), w_full()])
                .child(status("Could not read services", DeskPaint::Danger))
                .child(DESK_CAPTION.label(
                    &tokens,
                    format!(
                        "Check that the {} service manager is running.",
                        if view.scope == Scope::User { "user" } else { "system" }
                    ),
                ))
                .child(bingux_ui::desktop::desk_button("Try again", move |()| {
                    retry.services(ServicesCommand::Refresh);
                }))
                .into_element()
        } else {
            rect()
                .width(Size::fill())
                .height(Size::px(360.0))
                .child(ProcessTable {
                    mode: Mode::Services,
                    total: view.units.len(),
                    records,
                    menu: Some(menu),
                })
                .into_element()
        };
        rect()
            .tw(&tokens, &[flex_col(), gap(S3), w_full()])
            .child(heading)
            .maybe_child((!view.action_error.is_empty()).then(|| {
                rect()
                    .tw(&tokens, &[flex_col(), w_full()])
                    .child(status(&view.action_error, DeskPaint::Danger))
                    .child(DESK_CAPTION.label(&tokens, view.action_detail.clone()))
                    .into_element()
            }))
            .maybe_child(
                (!view.status.is_empty() && view.action_error.is_empty() && !view.read_failed)
                    .then(|| status(&view.status, DeskPaint::Success)),
            )
            .child(body)
    }
}
