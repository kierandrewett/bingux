//! The metrics popup's Services page (`ServicesPanel.qml`): the title and the User and System switch, the table of units
//! ([`super::process_table`]), and the confirmation or the error of the last action. A list that could not be read is a message
//! in the table's place, with Try again.

use std::rc::Rc;

use bingux_ui::desktop::segment_rail;
use bingux_ui::embed::view::*;
use bingux_ui::icons::Icon;
use bingux_ui::prelude::{menu_item, use_tokens};
use bingux_ui::style::{
    Align, DESK_SMALL_STRONG, S3, Tw, flex_col, flex_row, gap, h_flex, h_full, items, justify,
    w_full,
};

use super::process_table::ProcessTable;
use super::state_message::{StateMessage, Tone};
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
            segment_rail(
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
            .sized(116.0, 30.0)
        };
        let heading = rect()
            .tw(
                &tokens,
                &[
                    flex_row(),
                    items(Align::Center),
                    justify(Align::Between),
                    w_full(),
                ],
            )
            .child(DESK_SMALL_STRONG.label(&tokens, "Services"))
            .child(scope);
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
            // A list that could not be read is not an empty list: the message takes the table's place.
            rect()
                .tw(&tokens, &[w_full(), h_flex()])
                .child(
                    StateMessage::new(Tone::Danger, "Could not read services")
                        .detail(format!(
                            "Check that the {} service manager is running.",
                            if view.scope == Scope::User {
                                "user"
                            } else {
                                "system"
                            }
                        ))
                        .action("Try again", move |()| {
                            retry.services(ServicesCommand::Refresh);
                        })
                        .fill()
                        .into_element(),
                )
                .into_element()
        } else {
            rect()
                .tw(&tokens, &[w_full(), h_flex()])
                .child(ProcessTable {
                    mode: Mode::Services,
                    total: view.units.len(),
                    records,
                    menu: Some(menu),
                    actions: Rc::clone(&actions),
                })
                .into_element()
        };
        rect()
            .tw(&tokens, &[flex_col(), gap(S3), w_full(), h_full()])
            .child(heading)
            .maybe_child((!view.action_error.is_empty()).then(|| {
                StateMessage::new(Tone::Danger, view.action_error.clone())
                    .detail(view.action_detail.clone())
                    .compact()
                    .into_element()
            }))
            .maybe_child(
                (!view.status.is_empty() && view.action_error.is_empty() && !view.read_failed)
                    .then(|| {
                        StateMessage::new(Tone::Success, view.status.clone())
                            .compact()
                            .into_element()
                    }),
            )
            .child(body)
    }
}
