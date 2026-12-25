//! The table of the Processes and Services pages (`ProcessTable.qml`): a search field with the count, then the desktop table
//! with its rows, sort and state colours. What a row is and how rows are ordered is in [`crate::records`].

use std::cell::RefCell;
use std::rc::Rc;

use bingux_ui::app_icon::app_icon;
use bingux_ui::desktop::{
    AnchorRect, DeskColumn, DeskHeading, desk_table, symbolic_icon, table_text_end,
};
use bingux_ui::embed::view::*;
use bingux_ui::prelude::{MenuItem, Selection, search_field, use_tokens};
use bingux_ui::style::{
    Align, DESK_CAPTION, DESK_SMALL, DeskPaint, IconSize, S2, S3, TextSize, Tw, flex_col, flex_row,
    gap, grow_children, items, w_full,
};
use bingux_ui::typography::{Ink, TextStyle};

use super::{Actions, Tip};
use crate::records::{self, Mode, Record, Sort, Tone};
use bingux_statusd_client::readout;

/// The menu of the rows a menu was asked for, given their keys.
pub type MenuFn = Rc<dyn Fn(&[String]) -> Vec<MenuItem>>;

/// The table and the search above it.
#[derive(Clone)]
pub struct ProcessTable {
    pub mode: Mode,
    pub records: Rc<Vec<Record>>,
    /// How many there are before the search, for the count.
    pub total: usize,
    pub menu: Option<MenuFn>,
    /// Where a row's tooltip is asked for.
    pub actions: Rc<dyn Actions>,
}

impl PartialEq for ProcessTable {
    fn eq(&self, other: &Self) -> bool {
        self.mode == other.mode
            && Rc::ptr_eq(&self.records, &other.records)
            && self.total == other.total
            && self.menu.as_ref().map(Rc::as_ptr) == other.menu.as_ref().map(Rc::as_ptr)
            && Rc::ptr_eq(&self.actions, &other.actions)
    }
}

fn tone_paint(tone: Tone) -> DeskPaint {
    match tone {
        Tone::Success => DeskPaint::Success,
        Tone::Danger => DeskPaint::Danger,
        Tone::Warning => DeskPaint::Warning,
        Tone::Muted => DeskPaint::Muted,
    }
}

impl Component for ProcessTable {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mode = self.mode;
        let mut search = use_state(String::new);
        let mut selection = use_state(Selection::<String>::new);
        let mut sort = use_state(move || match mode {
            Mode::Processes => Sort::new("CPU", true),
            Mode::Services => Sort::new("Name", false),
        });
        let mut hovered = use_state(|| false);
        let order = use_hook(|| Rc::new(RefCell::new(Vec::<String>::new())));
        let needle = search.read().clone();

        // Rows keep their places while the pointer is over the table or rows are selected.
        let held = *hovered.read() || !selection.read().is_empty();
        let rows: Vec<Record> = {
            let sorted = records::arrange(&self.records, &needle, &sort.read(), mode);
            let ordered = if held {
                records::hold(sorted, &order.borrow())
            } else {
                sorted
            };
            *order.borrow_mut() = ordered.iter().map(|record| record.key.clone()).collect();
            ordered.into_iter().cloned().collect()
        };
        let groups = {
            let matching: Vec<&Record> = self
                .records
                .iter()
                .filter(|record| records::matches(record, &needle, mode))
                .collect();
            records::state_groups(&matching)
        };
        let shown = rows.len();
        let selected = selection.read().len();
        let columns = match mode {
            Mode::Processes => vec![
                DeskColumn::flex(136.0),
                DeskColumn::fixed(76.0).align_end(),
                DeskColumn::fixed(90.0).align_end(),
                DeskColumn::fixed(84.0).align_end(),
                DeskColumn::fixed(88.0),
            ],
            Mode::Services => vec![DeskColumn::flex(160.0), DeskColumn::fixed(100.0)],
        };
        let headings: Vec<DeskHeading> = records::columns(mode)
            .iter()
            .map(|key| DeskHeading {
                label: sort.read().label(key, &groups),
                sorted: sort.read().key == *key,
            })
            .collect();
        let keys = records::columns(mode);
        let press_groups = groups.clone();
        let mut table = desk_table(
            Rc::new(rows),
            columns,
            |record: &Record| record.key.clone(),
            move |record, tokens| cells(mode, record, tokens),
        )
        .row_height(records::row_height(mode))
        .headings(headings)
        .selection(selection)
        .label(match mode {
            Mode::Processes => "Processes",
            Mode::Services => "Services",
        })
        .on_sort(move |column: usize| {
            let next = sort.peek().pressed(keys[column], &press_groups);
            sort.set(next);
            selection.write().clear();
        });
        if let Some(menu) = self.menu.clone() {
            table = table.row_menu(move |keys: &[String]| menu(keys));
        }
        {
            let (records, actions) = (Rc::clone(&self.records), Rc::clone(&self.actions));
            table = table.on_row_hover(move |hover: Option<(String, AnchorRect)>| {
                let row = hover.and_then(|(key, anchor)| {
                    let record = records.iter().find(|record| record.key == key)?;
                    let tip = Tip::new(records::tooltip_text(record, mode))
                        .above()
                        .max_width(match mode {
                            Mode::Processes => 640.0,
                            Mode::Services => 320.0,
                        })
                        .timeout(match mode {
                            Mode::Processes => None,
                            Mode::Services => Some(std::time::Duration::from_secs(8)),
                        });
                    Some((key, anchor, tip))
                });
                actions.row_tip(row);
            });
        }

        let count = if selected > 0 {
            format!("{selected} selected")
        } else {
            format!("{shown} / {}", self.total)
        };
        rect()
            .tw(
                &tokens,
                &[flex_col(), gap(S3), w_full(), bingux_ui::style::h_full()],
            )
            .child(
                rect()
                    .tw(
                        &tokens,
                        &[
                            flex_row(),
                            items(Align::Center),
                            gap(S2),
                            w_full(),
                            grow_children(),
                        ],
                    )
                    .child(
                        rect().width(Size::flex(1.0)).child(
                            search_field(search, move |text: String| {
                                search.set(text);
                                selection.write().clear();
                            })
                            .placeholder(match mode {
                                Mode::Processes => "Search processes",
                                Mode::Services => "Search services",
                            })
                            .desk()
                            .fill_width(),
                        ),
                    )
                    .child(DESK_CAPTION.label(&tokens, count)),
            )
            .child(
                rect()
                    .tw(&tokens, &[w_full(), bingux_ui::style::h_flex()])
                    .on_pointer_enter(move |_| hovered.set_if_modified(true))
                    .on_pointer_leave(move |_| hovered.set_if_modified(false))
                    .child(table),
            )
    }
}

/// The cells of a row, one per column.
fn cells(mode: Mode, record: &Record, tokens: &bingux_ui::theme::Tokens) -> Vec<Element> {
    let numeric = TextStyle {
        tabular: true,
        ..DESK_SMALL
    };
    let name = rect()
        .width(Size::fill())
        .horizontal()
        .cross_align(Alignment::Center)
        .padding((0.0, 6.0))
        .child(
            rect().width(Size::px(24.0)).child(match mode {
                Mode::Processes => app_icon(
                    if record.icon.is_empty() {
                        "application-x-executable"
                    } else {
                        record.icon.as_str()
                    },
                    IconSize::Row,
                )
                .into_element(),
                Mode::Services => symbolic_icon("preferences-system-symbolic")
                    .size(IconSize::Row)
                    .into_element(),
            }),
        )
        .child(
            rect()
                .width(Size::flex(1.0))
                .spacing(3.0)
                .child(
                    DESK_SMALL
                        .label(tokens, record.name.clone())
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis),
                )
                .maybe_child(
                    (mode == Mode::Services && !record.description.is_empty()).then(|| {
                        TextStyle {
                            size: TextSize::Xs,
                            ..DESK_CAPTION
                        }
                        .label(tokens, record.description.clone())
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis)
                    }),
                ),
        )
        .into_element();
    let tone = records::tone_of(&record.state);
    let state = rect()
        .width(Size::fill())
        .horizontal()
        .cross_align(Alignment::Center)
        .padding((0.0, 6.0))
        .child(
            rect()
                .width(Size::px(6.0))
                .height(Size::px(6.0))
                .corner_radius(3.0)
                .background(tone_paint(tone).color(tokens)),
        )
        .child(
            rect()
                .width(Size::flex(1.0))
                .padding((0.0, 0.0, 0.0, 6.0))
                .child(
                    DESK_SMALL
                        .in_ink(Ink::Desk(tone_paint(tone)))
                        .label(tokens, records::state_name(&record.state))
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis),
                ),
        )
        .into_element();
    match mode {
        Mode::Services => vec![name, state],
        Mode::Processes => vec![
            name,
            table_text_end(
                tokens,
                numeric,
                record
                    .cpu
                    .map_or_else(|| "\u{2014}".to_owned(), |cpu| format!("{cpu:.1}%")),
            ),
            table_text_end(tokens, numeric, readout::format_bytes(record.memory)),
            table_text_end(tokens, numeric, record.pid.to_string()),
            state,
        ],
    }
}
