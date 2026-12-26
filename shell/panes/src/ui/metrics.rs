//! The metrics popup (`SystemMetricsPopup.qml`, `SystemPerformance.qml`): the page tabs, the Overview, the Processes page, the
//! Services page, and the customise page that picks the monitors of the bar's pill.

use std::rc::Rc;

use bingux_ui::desktop::{control_switch, page_tabs};
use bingux_ui::embed::view::*;
use bingux_ui::style::desktop::space;
use bingux_ui::style::{
    Align, DESK_CAPTION, DESK_HEADING, DESK_TEXT, S2, S3, S4, Tw, flex_col, flex_row, gap,
    grow_children, h_flex, h_full, items, p, w_full,
};
use bingux_ui::surface::tokens_now;

use bingux_ui::icons::Icon;
use bingux_ui::prelude::menu_item;

use super::overview::Overview;
use super::process_table::ProcessTable;
use super::{Actions, Ctx, MetricsCommand};
use crate::process_action::Action as ProcessAction;
use crate::records::{Mode, Record};
use bingux_statusd_client::metrics::Metrics;
use bingux_statusd_client::monitor::Monitor;
use bingux_statusd_client::readout;

/// The width of the performance page and of the customise page.
pub const WIDTH: f64 = 520.0;
pub const CUSTOMISE_WIDTH: f64 = 336.0;
/// The most the popup is high (`SystemMetricsPopup.qml`: `Math.min(640, maximumPopupHeight)`).
const MOST_HEIGHT: f64 = 640.0;
/// What a table page is high: the tabs, the gap under them and the 360 px of the page (`SystemPerformance.qml`), in the card's
/// 16 px of padding.
const TABLE_PAGE_HEIGHT: f64 = 16.0 * 2.0 + 32.0 + 16.0 + 360.0;

/// The page of the popup on show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Usage,
    Processes,
    Services,
}

impl Page {
    fn key(self) -> &'static str {
        match self {
            Page::Usage => "usage",
            Page::Processes => "processes",
            Page::Services => "services",
        }
    }
}

/// What the popup shows besides the readings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct View {
    pub page: Page,
    /// The 5 minute range rather than the minute.
    pub long: bool,
    /// The customise page rather than the performance page.
    pub customising: bool,
}

/// The popup's root.
#[derive(Clone, PartialEq)]
pub struct MetricsPopup {
    pub ctx: Ctx,
}

impl Component for MetricsPopup {
    fn render(&self) -> impl IntoElement {
        let model = self.ctx.model();
        let view = *model.metrics_view.read();
        let metrics = model.metrics.read().clone();
        let monitors = model.monitors.read().clone();
        let actions = Rc::clone(self.ctx.actions());
        if view.customising {
            return customise(&metrics, &monitors, &actions);
        }
        performance(&self.ctx, view, &actions)
    }
}

fn customise(metrics: &Metrics, monitors: &[Monitor], actions: &Rc<dyn Actions>) -> Element {
    let tokens = tokens_now();
    let rows = Monitor::ALL.into_iter().map(|monitor| {
        let shown = monitors.contains(&monitor);
        let supported = readout::supported(monitor, metrics.sample.as_ref());
        let enabled = (supported || shown) && (!shown || monitors.len() > 1);
        let value = metrics.sample.as_ref().map_or_else(
            || "\u{2014}".to_owned(),
            |sample| {
                readout::text(
                    monitor,
                    readout::numeric(monitor, sample),
                    sample.swap_total,
                )
            },
        );
        let toggle = Rc::clone(actions);
        rect()
            .height(Size::px(40.0))
            .tw(
                &tokens,
                &[
                    flex_row(),
                    items(Align::Center),
                    gap(S3),
                    w_full(),
                    grow_children(),
                    bingux_ui::style::px(S3),
                ],
            )
            .child(
                rect()
                    .width(Size::flex(1.0))
                    .child(DESK_TEXT.label(&tokens, readout::title(monitor))),
            )
            .child(DESK_CAPTION.label(&tokens, value))
            .child(
                rect()
                    .opacity(if enabled { 1.0 } else { 0.45 })
                    .child(control_switch(shown, move |on: bool| {
                        if enabled {
                            toggle.metrics(MetricsCommand::Show(monitor, on));
                        }
                    })),
            )
            .into_element()
    });
    rect()
        .tw(&tokens, &[flex_col(), gap(S3), w_full()])
        .child(DESK_HEADING.label(&tokens, "System monitors"))
        .child(rect().tw(&tokens, &[flex_col(), w_full()]).children(rows))
        .into_element()
}

/// The performance page: the page tabs over the page on show. The Overview scrolls; the tables fill what the tabs leave.
fn performance(ctx: &Ctx, view: View, actions: &Rc<dyn Actions>) -> Element {
    let tokens = tokens_now();
    let select = Rc::clone(actions);
    let tabs = page_tabs(
        [Page::Usage, Page::Processes, Page::Services]
            .into_iter()
            .zip(["Overview", "Processes", "Services"])
            .map(|(page, name)| (page.key().to_owned(), name.to_owned()))
            .collect(),
        view.page.key(),
        move |key: String| {
            let page = match key.as_str() {
                "processes" => Page::Processes,
                "services" => Page::Services,
                _ => Page::Usage,
            };
            select.metrics(MetricsCommand::Page(page));
        },
    );
    let body: Element = match view.page {
        Page::Usage => ScrollView::new()
            .width(Size::fill())
            .height(Size::fill())
            .child(Overview { ctx: ctx.clone() })
            .into_element(),
        Page::Processes => ProcessesPage { ctx: ctx.clone() }.into_element(),
        Page::Services => super::services::ServicesPage { ctx: ctx.clone() }.into_element(),
    };
    rect()
        .tw(&tokens, &[flex_col(), gap(S4), w_full(), h_full()])
        .child(tabs)
        .child(rect().tw(&tokens, &[w_full(), h_flex()]).child(body))
        .into_element()
}

fn message(text: &str) -> impl IntoElement {
    let tokens = tokens_now();
    rect()
        .tw(&tokens, &[w_full(), p(S2)])
        .child(DESK_CAPTION.label(&tokens, text.to_owned()))
}

/// The Processes page (`HardwareDetails.qml`, `ProcessTable.qml`): the table of every process, and under it what the last action
/// said.
#[derive(Clone, PartialEq)]
pub struct ProcessesPage {
    pub ctx: Ctx,
}

impl Component for ProcessesPage {
    fn render(&self) -> impl IntoElement {
        let tokens = tokens_now();
        let model = self.ctx.model();
        let metrics = model.metrics.read().clone();
        let note = model.process_note.read().clone();
        let actions = Rc::clone(self.ctx.actions());
        let Some(hardware) = metrics.hardware.as_ref() else {
            return message("No process list yet.").into_element();
        };
        let applications = model.applications.read().clone();
        let records: Vec<Record> = hardware
            .processes
            .iter()
            .map(|process| {
                let found = applications.lookup(&process.name, &process.command);
                Record {
                    key: format!("{}:{}", process.pid, process.start_time),
                    pid: process.pid,
                    name: process.name.clone(),
                    executable: process.command.clone(),
                    cpu: Some(process.cpu),
                    memory: process.memory,
                    state: process.state.clone(),
                    start_time: process.start_time,
                    command_line: crate::records::command_line(&process.argv),
                    icon: found.map(|found| found.icon.clone()).unwrap_or_default(),
                    app_name: found.map(|found| found.name.clone()).unwrap_or_default(),
                    ..Record::default()
                }
            })
            .collect();
        let known = Rc::new(records);
        let by_key = Rc::clone(&known);
        let menu: super::process_table::MenuFn = Rc::new(move |keys: &[String]| {
            let chosen: Vec<&Record> = keys
                .iter()
                .filter_map(|key| by_key.iter().find(|record| record.key == *key))
                .collect();
            let targets: Vec<_> = chosen.iter().map(|r| (r.pid, r.start_time)).collect();
            let signals = !chosen.is_empty() && chosen.iter().all(|r| r.start_time != 0);
            let heading = match chosen.as_slice() {
                [] => String::new(),
                [one] => format!("{} \u{b7} {}", one.name, one.pid),
                many => format!("{} processes selected", many.len()),
            };
            let many = chosen.len() > 1;
            let item = |label: &str, icon: Icon, action: ProcessAction, enabled: bool| {
                let (act, targets) = (Rc::clone(&actions), targets.clone());
                let item = menu_item(label.to_owned(), move |()| {
                    act.metrics(MetricsCommand::Process(action, targets.clone()));
                })
                .icon(icon);
                if enabled { item } else { item.disabled() }
            };
            vec![
                menu_item(heading, |()| {}).disabled(),
                item(
                    if many { "Copy PIDs" } else { "Copy PID" },
                    Icon::EditCopy,
                    ProcessAction::Copy,
                    true,
                ),
                item("Pause", Icon::Pause, ProcessAction::Pause, signals),
                item(
                    "Resume",
                    Icon::MediaPlaybackStart,
                    ProcessAction::Resume,
                    signals,
                ),
                item(
                    if many { "End processes" } else { "End process" },
                    Icon::MediaPlaybackStop,
                    ProcessAction::End,
                    signals,
                ),
                item(
                    "Force quit",
                    Icon::DialogError,
                    ProcessAction::Kill,
                    signals,
                ),
            ]
        });
        rect()
            .tw(
                &tokens,
                &[flex_col(), gap(space::LIST_GAP), w_full(), h_full()],
            )
            .child(
                rect()
                    .tw(&tokens, &[w_full(), h_flex()])
                    .child(ProcessTable {
                        mode: Mode::Processes,
                        total: hardware.process_count as usize,
                        records: known,
                        menu: Some(menu),
                        actions: Rc::clone(self.ctx.actions()),
                    }),
            )
            .maybe_child((!note.is_empty()).then(|| DESK_CAPTION.label(&tokens, note)))
            .into_element()
    }
}

/// The popup's size: the customise page is a fixed card, the Overview takes what the output leaves up to 640 px, and a table
/// page is as high as its 360 px table (`SystemPerformance.qml`: `implicitHeight`).
pub fn size(view: View, room: f64) -> (f64, f64) {
    if view.customising {
        return (CUSTOMISE_WIDTH, 16.0 * 2.0 + 24.0 + 12.0 + 9.0 * 40.0);
    }
    let most = room.min(MOST_HEIGHT);
    match view.page {
        Page::Usage => (WIDTH, most),
        Page::Processes | Page::Services => (WIDTH, TABLE_PAGE_HEIGHT.min(most)),
    }
}
