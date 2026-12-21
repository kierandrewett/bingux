//! The metrics popup (`SystemMetricsPopup.qml`, `SystemPerformance.qml`): the Overview with the processor, memory, swap, network
//! and disk graphs and the hardware lists, the Processes page, the Services page, and the customise page that picks the monitors
//! of the bar's pill.

use std::rc::Rc;

use bingux_ui::desktop::{
    GraphSeries, control_switch, desk_button, graph_peak, graph_window, metric_graph, rate_maximum,
};
use bingux_ui::embed::view::*;
use bingux_ui::style::{
    Align, DESK_CAPTION, DESK_HEADING, DESK_TEXT, DESK_TEXT_STRONG, DeskPaint, Paint, S1, S2, S3,
    S4, Tw, bg, flex_col, flex_row, gap, items, p, w_full,
};
use bingux_ui::surface::tokens_now;

use bingux_ui::icons::Icon;
use bingux_ui::prelude::menu_item;

use super::process_table::ProcessTable;
use super::{Actions, Ctx, MetricsCommand};
use crate::config::Monitor;
use crate::model::{Metrics, Sample};
use crate::process_action::Action as ProcessAction;
use crate::readout;
use crate::records::{Mode, Record};

/// A monitor's history as a graph plots it.
type Plot = Rc<Vec<(f64, Option<f64>)>>;

/// The width of the performance page and of the customise page.
pub const WIDTH: f64 = 520.0;
pub const CUSTOMISE_WIDTH: f64 = 336.0;

/// The page of the popup on show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Usage,
    Processes,
    Services,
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
        performance(&self.ctx, &metrics, view, &actions)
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

fn performance(ctx: &Ctx, metrics: &Metrics, view: View, actions: &Rc<dyn Actions>) -> Element {
    let tokens = tokens_now();
    let tabs = rect().tw(&tokens, &[flex_row(), w_full()]).children(
        [Page::Usage, Page::Processes, Page::Services]
            .into_iter()
            .map(|page| {
                let name = match page {
                    Page::Usage => "Overview",
                    Page::Processes => "Processes",
                    Page::Services => "Services",
                };
                let select = Rc::clone(actions);
                rect()
                    .width(Size::flex(1.0))
                    .child(
                        desk_button(name, move |()| select.metrics(MetricsCommand::Page(page)))
                            .flat(),
                    )
                    .into_element()
            }),
    );
    let waiting = (!metrics.available).then(|| {
        DESK_CAPTION
            .label(&tokens, "Waiting for live readings\u{2026}")
            .into_element()
    });
    let body = match view.page {
        Page::Usage => usage(metrics, view, actions),
        Page::Processes => ProcessesPage { ctx: ctx.clone() }.into_element(),
        Page::Services => super::services::ServicesPage { ctx: ctx.clone() }.into_element(),
    };
    rect()
        .tw(&tokens, &[flex_col(), gap(S4), w_full()])
        .child(tabs)
        .maybe_child(waiting)
        .child(body)
        .into_element()
}

fn message(text: &str) -> impl IntoElement {
    let tokens = tokens_now();
    rect()
        .tw(&tokens, &[w_full(), p(S2)])
        .child(DESK_CAPTION.label(&tokens, text.to_owned()))
}

/// One graph with its title, its big number and its range.
fn graph_block(
    metrics: &Metrics,
    view: View,
    title: &str,
    monitors: &[Monitor],
    big: Monitor,
) -> Element {
    let tokens = tokens_now();
    let duration = if view.long { 300_000.0 } else { 60_000.0 };
    let sample = metrics.sample.as_ref();
    let series: Vec<(Monitor, Plot)> = monitors
        .iter()
        .map(|monitor| {
            let points = metrics
                .history
                .iter()
                .map(|point| (point.at as f64, readout::plot(*monitor, point)))
                .collect();
            (*monitor, Rc::new(points))
        })
        .collect();
    let windows: Vec<Vec<(f64, Option<f64>)>> = series
        .iter()
        .map(|(_, points)| graph_window(points, metrics.chart_time as f64, duration))
        .collect();
    let peak = windows.iter().map(|w| graph_peak(w)).fold(0.0, f64::max);
    let fixed = readout::maximum(big, sample.and_then(|s| s.logical_cpus), peak);
    let maximum = if fixed > 0.0 {
        fixed
    } else {
        let refs: Vec<&[(f64, Option<f64>)]> = windows.iter().map(Vec::as_slice).collect();
        rate_maximum(&refs)
    };
    let value = sample.map_or_else(
        || "\u{2014}".to_owned(),
        |sample| readout::text(big, readout::numeric(big, sample), sample.swap_total),
    );
    let usage = sample.and_then(|s| readout::numeric(big, s));
    let colour = match readout::usage(
        usage.filter(|_| matches!(big, Monitor::Cpu | Monitor::Memory | Monitor::Swap)),
    ) {
        readout::Usage::Normal => Paint::Desk(DeskPaint::Text),
        readout::Usage::Warning => Paint::Desk(DeskPaint::Warning),
        readout::Usage::Danger => Paint::Desk(DeskPaint::Danger),
    };
    let lines: Vec<GraphSeries> = series
        .into_iter()
        .enumerate()
        .map(|(index, (_, points))| {
            GraphSeries::new(points)
                .ink(if index == 0 {
                    Paint::Accent
                } else {
                    Paint::Desk(DeskPaint::Muted)
                })
                .filled()
        })
        .collect();
    rect()
        .tw(&tokens, &[flex_col(), gap(S1), w_full()])
        .child(DESK_CAPTION.label(&tokens, title.to_owned()))
        .child(
            bingux_ui::typography::TextStyle {
                size: bingux_ui::style::TextSize::Metric,
                ..DESK_TEXT_STRONG
            }
            .label_in_paint(&tokens, value, colour),
        )
        .child(
            metric_graph(lines)
                .end(metrics.chart_time as f64)
                .duration(duration)
                .maximum(maximum)
                .height(80.0)
                .detailed(true),
        )
        .child(
            rect()
                .tw(&tokens, &[flex_row(), w_full()])
                .child(rect().width(Size::flex(1.0)).child(DESK_CAPTION.label(
                    &tokens,
                    if view.long {
                        "5 minutes ago"
                    } else {
                        "1 minute ago"
                    },
                )))
                .child(DESK_CAPTION.label(&tokens, "Now")),
        )
        .into_element()
}

fn usage(metrics: &Metrics, view: View, actions: &Rc<dyn Actions>) -> Element {
    let tokens = tokens_now();
    let range = {
        let (short, long) = (Rc::clone(actions), Rc::clone(actions));
        rect()
            .tw(&tokens, &[flex_row(), gap(S1)])
            .child(
                desk_button("1m", move |()| short.metrics(MetricsCommand::Range(false)))
                    .flat()
                    .enabled(view.long),
            )
            .child(
                desk_button("5m", move |()| long.metrics(MetricsCommand::Range(true)))
                    .flat()
                    .enabled(!view.long),
            )
    };
    let two = |left: Element, right: Element| {
        rect()
            .tw(&tokens, &[flex_row(), gap(bingux_ui::style::S6), w_full()])
            .child(rect().width(Size::flex(1.0)).child(left))
            .child(rect().width(Size::flex(1.0)).child(right))
            .into_element()
    };
    let hardware = hardware(metrics);
    rect()
        .tw(&tokens, &[flex_col(), gap(bingux_ui::style::S6), w_full()])
        .child(
            rect()
                .tw(&tokens, &[flex_row(), items(Align::Center), w_full()])
                .child(
                    rect()
                        .width(Size::flex(1.0))
                        .child(DESK_TEXT_STRONG.label(&tokens, "Processor")),
                )
                .child(range),
        )
        .child(graph_block(
            metrics,
            view,
            "Usage",
            &[Monitor::Cpu],
            Monitor::Cpu,
        ))
        .child(two(
            graph_block(metrics, view, "Memory", &[Monitor::Memory], Monitor::Memory),
            graph_block(metrics, view, "Swap", &[Monitor::Swap], Monitor::Swap),
        ))
        .child(hardware)
        .child(graph_block(
            metrics,
            view,
            "Disk activity",
            &[Monitor::DiskRead, Monitor::DiskWrite],
            Monitor::DiskRead,
        ))
        .child(graph_block(
            metrics,
            view,
            "Network",
            &[Monitor::Receive, Monitor::Send],
            Monitor::Receive,
        ))
        .into_element()
}

/// The graphics processors and the volumes (`HardwareDetails.qml`, the `gpu` and `storage` pages).
fn hardware(metrics: &Metrics) -> Element {
    let tokens = tokens_now();
    let Some(hardware) = metrics.hardware.as_ref() else {
        return rect().into_element();
    };
    let mut column = rect().tw(&tokens, &[flex_col(), gap(S2), w_full()]);
    for gpu in &hardware.gpus {
        let busy = gpu.busy_percent.map_or_else(
            || "\u{2014}".to_owned(),
            |busy| format!("{}%", busy.round() as i64),
        );
        column = column.child(
            rect()
                .tw(&tokens, &[flex_row(), w_full()])
                .child(
                    rect()
                        .width(Size::flex(1.0))
                        .child(DESK_TEXT.label(&tokens, gpu.name.clone())),
                )
                .child(DESK_CAPTION.label(&tokens, busy)),
        );
    }
    for volume in &hardware.storage {
        let used = (volume.total - volume.available).max(0.0);
        column = column.child(
            rect()
                .tw(&tokens, &[flex_row(), w_full()])
                .child(
                    rect()
                        .width(Size::flex(1.0))
                        .child(DESK_TEXT.label(&tokens, volume.path.clone())),
                )
                .child(DESK_CAPTION.label(
                    &tokens,
                    format!(
                        "{} of {}",
                        readout::format_bytes(used),
                        readout::format_bytes(volume.total)
                    ),
                )),
        );
    }
    column.into_element()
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
            .tw(&tokens, &[flex_col(), gap(S2), w_full()])
            .child(
                rect()
                    .width(Size::fill())
                    .height(Size::px(420.0))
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

/// The popup's size: the customise page is a fixed card, the performance page grows to what fits.
pub fn size(customising: bool, room: f64) -> (f64, f64) {
    if customising {
        (CUSTOMISE_WIDTH, 16.0 * 2.0 + 24.0 + 12.0 + 9.0 * 40.0)
    } else {
        (WIDTH, room.min(640.0))
    }
}

#[allow(dead_code)]
fn sample_of(metrics: &Metrics) -> Option<&Sample> {
    metrics.sample.as_ref()
}
