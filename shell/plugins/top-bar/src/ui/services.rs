//! The metrics popup's Services page (`ServicesPanel.qml`, `ProcessTable.qml` in its services mode): the title and the User and
//! System switch, a search field and the count, the table of units with their state, and the confirmation or the error of the
//! last action. A list that could not be read is a message in the table's place, with Try again.

use std::rc::Rc;

use bingux_ui::embed::view::*;
use bingux_ui::prelude::{
    Column, Selection, SortDirection, TableStatus, data_table, menu_item, search_field, segmented,
    use_tokens,
};
use bingux_ui::style::{
    DESK_CAPTION, DESK_HEADING, DESK_TEXT, DeskPaint, S2, S3, Tw, flex_col, flex_row, gap,
    items, w_full, Align,
};
use bingux_ui::typography::TextStyle;

use super::{Ctx, ServicesCommand};
use crate::services::{Action, Scope, Unit, state_name};

/// The page's root.
#[derive(Clone, PartialEq)]
pub struct ServicesPage {
    pub ctx: Ctx,
}

/// Whether a unit matches what was typed (name, description or state, in any case).
pub fn matches(unit: &Unit, search: &str) -> bool {
    let needle = search.to_lowercase();
    needle.is_empty()
        || [&unit.unit, &unit.description, &unit.state]
            .iter()
            .any(|text| text.to_lowercase().contains(&needle))
}

impl Component for ServicesPage {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let view = self.ctx.model().services.read().clone();
        let actions = Rc::clone(self.ctx.actions());
        let mut search = use_state(String::new);
        let mut selection = use_state(Selection::<String>::new);
        let columns = use_hook(|| {
            vec![
                Column::text("name", "Name", |unit: &Unit| unit.unit.clone())
                    .flex()
                    .sort_by_text(),
                Column::text("description", "Description", |unit: &Unit| {
                    unit.description.clone()
                })
                .muted()
                .flex()
                .sort_by_text(),
                Column::text("state", "State", |unit: &Unit| state_name(&unit.state))
                    .width(96.0)
                    .sort_by(|a: &Unit, b: &Unit| {
                        state_name(&a.state).cmp(&state_name(&b.state))
                    }),
            ]
        });
        let shown: Vec<Unit> = view
            .units
            .iter()
            .filter(|unit| matches(unit, &search.read()))
            .cloned()
            .collect();
        let count = if selection.read().is_empty() {
            format!("{} / {}", shown.len(), view.units.len())
        } else {
            format!("{} selected", selection.read().len())
        };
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
        let table_status = if view.read_failed {
            let retry = Rc::clone(&actions);
            TableStatus::failed("Could not read services")
                .detail(format!(
                    "Check that the {} service manager is running.",
                    if view.scope == Scope::User { "user" } else { "system" }
                ))
                .retry(move |()| retry.services(ServicesCommand::Refresh))
        } else {
            TableStatus::Ready
        };
        let menu_actions = Rc::clone(&actions);
        let table = data_table(shown, columns, |unit: &Unit| unit.unit.clone())
            .id("services")
            .selection(selection)
            .sorted_by("name", SortDirection::Ascending)
            .status(table_status)
            .label("Services")
            .row_menu(move |units: &[String]| {
                [Action::Start, Action::Stop, Action::Restart]
                    .into_iter()
                    .map(|action| {
                        let (act, units) = (Rc::clone(&menu_actions), units.to_vec());
                        menu_item(
                            match action {
                                Action::Start => "Start",
                                Action::Stop => "Stop",
                                Action::Restart => "Restart",
                            },
                            move |()| act.services(ServicesCommand::Act(action, units.clone())),
                        )
                    })
                    .collect()
            });
        rect()
            .tw(&tokens, &[flex_col(), gap(S3), w_full()])
            .child(heading)
            .child(
                rect()
                    .tw(&tokens, &[flex_row(), items(Align::Center), gap(S2), w_full()])
                    .child(
                        rect().width(Size::flex(1.0)).child(
                            search_field(search, move |text: String| {
                                search.set(text);
                                selection.write().clear();
                            })
                            .placeholder("Search services")
                            .fill_width(),
                        ),
                    )
                    .child(DESK_CAPTION.label(&tokens, count)),
            )
            .maybe_child(
                (!view.action_error.is_empty()).then(|| {
                    rect()
                        .tw(&tokens, &[flex_col(), w_full()])
                        .child(status(&view.action_error, DeskPaint::Danger))
                        .child(DESK_CAPTION.label(&tokens, view.action_detail.clone()))
                        .into_element()
                }),
            )
            .maybe_child(
                (!view.status.is_empty() && view.action_error.is_empty() && !view.read_failed)
                    .then(|| status(&view.status, DeskPaint::Success)),
            )
            .child(
                rect()
                    .width(Size::fill())
                    .height(Size::px(320.0))
                    .child(table),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(name: &str, description: &str, state: &str) -> Unit {
        Unit {
            unit: name.into(),
            description: description.into(),
            state: state.into(),
        }
    }

    #[test]
    fn search_matches_name_description_and_state_in_any_case() {
        let u = unit("pipewire.service", "Multimedia Service", "running");
        assert!(matches(&u, ""));
        assert!(matches(&u, "PIPE"));
        assert!(matches(&u, "multimedia"));
        assert!(matches(&u, "Running"));
        assert!(!matches(&u, "bluetooth"));
    }
}
