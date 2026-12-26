//! The Overview page of the metrics popup (`SystemPerformance.qml`, `ProcessorDetails.qml`, `HardwareDetails.qml`): the processor
//! with its range switch, model, clock, a graph for each logical processor and the details list, then the memory and swap graphs,
//! the graphics processors, the volumes, and the disk and network traffic. The graphs are inspected under the pointer, and the
//! numbers over them follow it.

use std::rc::Rc;

use bingux_ui::desktop::{
    AnchorRect, GraphSeries, graph_peak, graph_window, metric_graph, rate_maximum, segment_rail,
    symbolic_icon,
};
use bingux_ui::embed::view::*;
use bingux_ui::style::desktop::space;
use bingux_ui::style::{
    Align, DESK_CAPTION, DESK_MICRO, DESK_SMALL, DESK_SMALL_STRONG, DESK_TEXT, DESK_TEXT_MEDIUM,
    DeskPaint, Dim, IconSize, Line, Paint, Radius, S1, S2, S3, S4, S5, TextSize, Tw, bg, border,
    desk_readout, flex_col, flex_row, gap, grow_children, h, items, justify, pt, rounded, w_flex,
    w_full,
};
use bingux_ui::surface::tokens_now;
use bingux_ui::typography::{Ink, TextStyle};

use super::metrics::View;
use super::{Ctx, MetricsCommand, Tip};
use bingux_statusd_client::metrics::Metrics;
use bingux_statusd_client::monitor::Monitor;
use bingux_statusd_client::readout::{self, Usage};
use bingux_statusd_client::sample::{Gpu, Hardware, Point, Volume};

/// A monitor's history as a graph plots it.
type Plot = Rc<Vec<(f64, Option<f64>)>>;

/// The logical processors in a row of the grid (`ProcessorDetails.qml`: at most 4, a column per 100 px).
const CORE_COLUMNS: usize = 4;

fn ink(usage: Usage) -> Paint {
    Paint::Desk(match usage {
        Usage::Normal => DeskPaint::Text,
        Usage::Warning => DeskPaint::Warning,
        Usage::Danger => DeskPaint::Danger,
    })
}

/// `Theme.usageColor(percent, normal)`.
fn usage_paint(percent: Option<f64>, normal: Paint) -> Paint {
    match readout::usage(percent) {
        Usage::Normal => normal,
        other => ink(other),
    }
}

/// A reading as `RollingNumber.qml` draws it: the digits roll from the old value to the new, 140 ms, and what is no number (a
/// dash) stays text. `prefix` stays where it is before the digits.
fn rolling_readout(size: TextSize, prefix: &str, value: &str, paint: Paint) -> Element {
    let tokens = tokens_now();
    let style = desk_readout(size);
    match readout::split_value(value) {
        Some((number, decimals, suffix)) => {
            let style = TextStyle {
                ink: match paint {
                    Paint::Desk(desk) => Ink::Desk(desk),
                    Paint::Accent => Ink::Accent,
                    _ => Ink::Text,
                },
                ..style
            };
            let mut shown = bingux_ui::motion::animated_number(number)
                .decimals(decimals)
                .suffix(suffix)
                .style(style)
                .silent();
            if !prefix.is_empty() {
                shown = shown.prefix(prefix);
            }
            shown.into_element()
        }
        None => style
            .label_in_paint(&tokens, format!("{prefix}{value}"), paint)
            .into_element(),
    }
}

/// One side of a row: the first at the leading edge and the last at the trailing edge.
fn spread(left: Element, right: Element) -> Element {
    let tokens = tokens_now();
    rect()
        .tw(
            &tokens,
            &[
                flex_row(),
                items(Align::Center),
                justify(Align::Between),
                w_full(),
            ],
        )
        .child(left)
        .child(right)
        .into_element()
}

fn history_of(metrics: &Metrics, monitor: Monitor) -> Plot {
    Rc::new(
        metrics
            .history
            .iter()
            .map(|point| (point.at as f64, readout::plot(monitor, point)))
            .collect(),
    )
}

fn point_at(metrics: &Metrics, at: Option<f64>) -> Option<&Point> {
    let at = at?;
    metrics.history.iter().find(|point| point.at as f64 == at)
}

fn duration(view: View) -> f64 {
    if view.long { 300_000.0 } else { 60_000.0 }
}

fn percent(used: f64, total: f64) -> Option<f64> {
    (total > 0.0).then(|| used / total * 100.0)
}

/// The page.
#[derive(Clone, PartialEq)]
pub struct Overview {
    pub ctx: Ctx,
}

impl Component for Overview {
    fn render(&self) -> impl IntoElement {
        let tokens = tokens_now();
        let model = self.ctx.model();
        let metrics = model.metrics.read().clone();
        let waiting = (!metrics.available).then(|| {
            DESK_CAPTION
                .label(&tokens, "Waiting for live readings\u{2026}")
                .into_element()
        });
        rect()
            .tw(&tokens, &[flex_col(), gap(S4), w_full()])
            .maybe_child(waiting)
            .child(ProcessorDetails {
                ctx: self.ctx.clone(),
            })
            .child(
                rect()
                    .tw(&tokens, &[flex_col(), gap(S5), w_full()])
                    .child(
                        rect()
                            .tw(&tokens, &[flex_col(), gap(S3), w_full()])
                            .child(UsageGraph {
                                ctx: self.ctx.clone(),
                                monitor: Monitor::Memory,
                            })
                            .child(
                                rect()
                                    .tw(&tokens, &[w_full()])
                                    .child(UsageGraph {
                                        ctx: self.ctx.clone(),
                                        monitor: Monitor::Swap,
                                    })
                                    .tw(&tokens, &[pt(S2)]),
                            )
                            .maybe_child(
                                metrics
                                    .sample
                                    .as_ref()
                                    .and_then(|sample| sample.swap_total)
                                    .map(|total| {
                                        DESK_CAPTION.label(
                                            &tokens,
                                            format!(
                                                "{} swap capacity",
                                                readout::format_bytes(total as f64)
                                            ),
                                        )
                                    }),
                            ),
                    )
                    .child(gpu_section(metrics.hardware.as_ref()))
                    .child(
                        rect()
                            .tw(&tokens, &[flex_col(), gap(S5), w_full()])
                            .child(storage_section(&self.ctx, metrics.hardware.as_ref()))
                            .child(TrafficGraph {
                                ctx: self.ctx.clone(),
                                title: "Disk activity",
                                read: Monitor::DiskRead,
                                write: Monitor::DiskWrite,
                            }),
                    ),
            )
            .child(TrafficGraph {
                ctx: self.ctx.clone(),
                title: "Network",
                read: Monitor::Receive,
                write: Monitor::Send,
            })
            .into_element()
    }
}

/// The processor: its heading and range switch, model, load and clock, a graph per logical processor, and the details.
#[derive(Clone, PartialEq)]
struct ProcessorDetails {
    ctx: Ctx,
}

impl Component for ProcessorDetails {
    fn render(&self) -> impl IntoElement {
        let tokens = tokens_now();
        let model = self.ctx.model();
        let metrics = model.metrics.read().clone();
        let view = *model.metrics_view.read();
        let actions = Rc::clone(self.ctx.actions());
        let sample = metrics.sample.as_ref();
        let hardware = metrics.hardware.as_ref();
        let dash = || readout::NONE.to_owned();

        let range = {
            let pick = Rc::clone(&actions);
            segment_rail(
                vec![
                    ("1m".to_owned(), "1m".to_owned()),
                    ("5m".to_owned(), "5m".to_owned()),
                ],
                if view.long { "5m" } else { "1m" },
                move |key: String| pick.metrics(MetricsCommand::Range(key == "5m")),
            )
            .sized(88.0, 28.0)
            .small_corners()
        };
        let header = spread(
            DESK_SMALL_STRONG.label(&tokens, "Processor").into_element(),
            range.into_element(),
        );
        let model_name = hardware
            .map(|hardware| hardware.cpu_model.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "CPU".to_owned());
        let cpu = sample.and_then(|sample| sample.cpu);
        let clock = hardware
            .and_then(|hardware| hardware.cpu_mhz)
            .filter(|mhz| *mhz > 0.0)
            .map_or_else(dash, |mhz| format!("{:.2} GHz", mhz / 1000.0));
        let load = spread(
            rolling_readout(
                TextSize::Stat,
                "",
                &readout::text(Monitor::Cpu, cpu, None),
                usage_paint(cpu, Paint::Desk(DeskPaint::Text)),
            ),
            TextStyle {
                size: TextSize::Heading,
                ..DESK_TEXT
            }
            .label(&tokens, clock)
            .into_element(),
        );
        let cores = sample
            .map(|sample| sample.cores.clone())
            .unwrap_or_default();
        let summary = if cores.is_empty() {
            "Waiting for per-core readings\u{2026}".to_owned()
        } else {
            format!("{} logical processors \u{b7} 0\u{2013}100%", cores.len())
        };
        let grid = {
            let mut grid = rect().tw(&tokens, &[flex_col(), gap(S4), w_full()]);
            for row in cores.chunks(CORE_COLUMNS) {
                let mut line =
                    rect().tw(&tokens, &[flex_row(), gap(S2), w_full(), grow_children()]);
                for slot in 0..CORE_COLUMNS {
                    line = line.child(match row.get(slot) {
                        Some((id, _)) => rect()
                            .tw(&tokens, &[w_flex()])
                            .child(CoreCell {
                                ctx: self.ctx.clone(),
                                id: *id,
                            })
                            .into_element(),
                        None => rect().tw(&tokens, &[w_flex()]).into_element(),
                    });
                }
                grid = grid.child(line);
            }
            grid
        };
        let extra = |label: &str, reading: String| -> Element {
            spread(
                DESK_CAPTION.label(&tokens, label.to_owned()).into_element(),
                DESK_SMALL.label(&tokens, reading).into_element(),
            )
        };
        let load_average = sample.map_or_else(dash, |sample| {
            [sample.load1, sample.load5, sample.load15]
                .map(|value| value.map_or_else(dash, |value| format!("{value:.2}")))
                .join(" / ")
        });
        let details = rect()
            .tw(&tokens, &[flex_col(), gap(space::LIST_GAP), w_full()])
            .tw(&tokens, &[pt(S1)])
            .child(extra(
                "Temperature",
                sample
                    .and_then(|sample| sample.temperature)
                    .map_or_else(dash, |celsius| format!("{}\u{b0}C", celsius.round() as i64)),
            ))
            .child(extra(
                "Logical processors",
                sample
                    .and_then(|sample| sample.logical_cpus)
                    .map_or_else(dash, |count| count.to_string()),
            ))
            .child(extra("Load average", load_average))
            .child(extra(
                "Uptime",
                hardware
                    .and_then(|hardware| hardware.uptime_seconds)
                    .map_or_else(dash, uptime),
            ))
            .child(extra(
                "Kernel",
                hardware
                    .map(|hardware| hardware.kernel.clone())
                    .filter(|kernel| !kernel.is_empty())
                    .unwrap_or_else(dash),
            ));
        rect()
            .tw(&tokens, &[flex_col(), gap(space::BLOCK_GAP), w_full()])
            .child(header)
            .child(DESK_CAPTION.label(&tokens, model_name))
            .child(load)
            .child(DESK_CAPTION.label(&tokens, summary))
            .child(grid)
            .child(details)
    }
}

/// `ProcessorDetails.uptime`.
fn uptime(seconds: f64) -> String {
    let days = (seconds / 86_400.0).floor() as i64;
    let hours = (seconds / 3600.0).floor() as i64 % 24;
    let minutes = (seconds / 60.0).floor() as i64 % 60;
    format!(
        "{}{hours}h {minutes}m",
        if days > 0 {
            format!("{days}d ")
        } else {
            String::new()
        }
    )
}

/// One logical processor: its name and load over its graph.
#[derive(Clone, PartialEq)]
struct CoreCell {
    ctx: Ctx,
    id: u32,
}

impl Component for CoreCell {
    fn render(&self) -> impl IntoElement {
        let tokens = tokens_now();
        let model = self.ctx.model();
        let metrics = model.metrics.read().clone();
        let view = *model.metrics_view.read();
        let mut inspected = use_state(|| None::<f64>);
        let id = self.id;
        let reading = match point_at(&metrics, *inspected.read()) {
            Some(point) => point
                .cores
                .iter()
                .find(|(core, _)| *core == id)
                .and_then(|(_, usage)| *usage),
            None if metrics.available => metrics
                .sample
                .as_ref()
                .and_then(|sample| sample.cores.iter().find(|(core, _)| *core == id))
                .and_then(|(_, usage)| *usage),
            None => None,
        };
        let points: Plot = Rc::new(
            metrics
                .history
                .iter()
                .map(|point| {
                    (
                        point.at as f64,
                        point
                            .cores
                            .iter()
                            .find(|(core, _)| *core == id)
                            .and_then(|(_, usage)| *usage),
                    )
                })
                .collect(),
        );
        let graph = metric_graph([GraphSeries::new(points).ink(Paint::Accent).filled()])
            .end(metrics.chart_time as f64)
            .duration(duration(view))
            .maximum(100.0)
            .height(54.0)
            .detailed(true)
            .on_inspect(move |at: Option<f64>| inspected.set_if_modified(at));
        rect()
            .tw(&tokens, &[flex_col(), gap(space::CORE_GAP), w_full()])
            .child(spread(
                DESK_MICRO
                    .label(&tokens, format!("CPU {id}"))
                    .into_element(),
                DESK_MICRO
                    .label_in_paint(
                        &tokens,
                        reading.map_or_else(
                            || readout::NONE.to_owned(),
                            |value| format!("{}%", value.round() as i64),
                        ),
                        usage_paint(reading, Paint::Desk(DeskPaint::Text)),
                    )
                    .into_element(),
            ))
            .child(
                // The frame of the graph is a 1 px `Theme.hover` border over it (`ProcessorDetails.qml`).
                rect()
                    .tw(
                        &tokens,
                        &[
                            w_full(),
                            border(Line::Stroke(Dim::Hairline, Paint::Desk(DeskPaint::Hover))),
                        ],
                    )
                    .child(graph),
            )
    }
}

/// A usage graph (`UsageGraph`): the title, the number, the graph and its scale.
#[derive(Clone, PartialEq)]
struct UsageGraph {
    ctx: Ctx,
    monitor: Monitor,
}

impl Component for UsageGraph {
    fn render(&self) -> impl IntoElement {
        let tokens = tokens_now();
        let model = self.ctx.model();
        let metrics = model.metrics.read().clone();
        let view = *model.metrics_view.read();
        let mut inspected = use_state(|| None::<f64>);
        let monitor = self.monitor;
        let sample = metrics.sample.as_ref();
        let point = point_at(&metrics, *inspected.read());
        let title = readout_title(monitor);
        let (used, total) = match (monitor, sample) {
            (Monitor::Memory, Some(sample)) => {
                (sample.memory_used as f64, sample.memory_total as f64)
            }
            (Monitor::Swap, Some(sample)) => (
                sample.swap_used.unwrap_or(0) as f64,
                sample.swap_total.unwrap_or(0) as f64,
            ),
            _ => (0.0, 0.0),
        };
        let share = match point {
            Some(point) => readout::plot(monitor, point),
            None if metrics.available => percent(used, total),
            None => None,
        };
        let value = match (point, sample) {
            (Some(point), _) => readout::text(
                monitor,
                readout::numeric_at(monitor, point),
                point.swap_total,
            ),
            (None, Some(sample)) => readout::text(
                monitor,
                readout::numeric(monitor, sample),
                sample.swap_total,
            ),
            _ => readout::NONE.to_owned(),
        };
        let note = (monitor == Monitor::Memory).then(|| match sample {
            Some(sample) => format!(
                "{} total \u{b7} {} available",
                readout::format_bytes(sample.memory_total as f64),
                readout::format_bytes(sample.memory_total.saturating_sub(sample.memory_used) as f64)
            ),
            None => format!(
                "Usage over the last {}",
                if view.long { "5 minutes" } else { "minute" }
            ),
        });
        let points = history_of(&metrics, monitor);
        let window = graph_window(&points, metrics.chart_time as f64, duration(view));
        let peak = graph_peak(&window);
        let graph = metric_graph([GraphSeries::new(points)
            .ink(Paint::Desk(DeskPaint::Muted))
            .filled()])
        .end(metrics.chart_time as f64)
        .duration(duration(view))
        .maximum(readout::maximum(monitor, None, peak))
        .height(56.0)
        .detailed(true)
        .on_inspect(move |at: Option<f64>| inspected.set_if_modified(at));
        rect()
            .tw(&tokens, &[flex_col(), gap(space::GRAPH_GAP), w_full()])
            .child(
                rect()
                    .tw(
                        &tokens,
                        &[h(Dim::Box7), flex_row(), items(Align::Center), w_full()],
                    )
                    .child(DESK_CAPTION.label(&tokens, title)),
            )
            .child(rolling_readout(
                TextSize::Metric,
                "",
                &value,
                usage_paint(share, Paint::Desk(DeskPaint::Text)),
            ))
            .maybe_child(note.map(|note| DESK_CAPTION.label(&tokens, note)))
            .child(graph)
            .child(spread(
                DESK_MICRO.label(&tokens, "0\u{2013}100%").into_element(),
                DESK_MICRO
                    .label(&tokens, format!("Peak {}%", peak.round() as i64))
                    .into_element(),
            ))
    }
}

fn readout_title(monitor: Monitor) -> &'static str {
    match monitor {
        Monitor::Swap => "Swap",
        _ => "Memory",
    }
}

/// A traffic graph (`TrafficGraph`): two rates over one graph that scales to its peak.
#[derive(Clone, PartialEq)]
struct TrafficGraph {
    ctx: Ctx,
    title: &'static str,
    read: Monitor,
    write: Monitor,
}

impl Component for TrafficGraph {
    fn render(&self) -> impl IntoElement {
        let tokens = tokens_now();
        let model = self.ctx.model();
        let metrics = model.metrics.read().clone();
        let view = *model.metrics_view.read();
        let mut inspected = use_state(|| None::<f64>);
        let sample = metrics.sample.as_ref();
        let point = point_at(&metrics, *inspected.read());
        let at = |monitor: Monitor| -> String {
            match (point, sample) {
                (Some(point), _) => {
                    readout::text(monitor, readout::numeric_at(monitor, point), None)
                }
                (None, Some(sample)) => {
                    readout::text(monitor, readout::numeric(monitor, sample), None)
                }
                _ => readout::NONE.to_owned(),
            }
        };
        let (read_prefix, write_prefix) = if self.read == Monitor::Receive {
            ("\u{2193} ", "\u{2191} ")
        } else {
            ("R ", "W ")
        };
        let read = history_of(&metrics, self.read);
        let write = history_of(&metrics, self.write);
        let windows = [
            graph_window(&read, metrics.chart_time as f64, duration(view)),
            graph_window(&write, metrics.chart_time as f64, duration(view)),
        ];
        let maximum = rate_maximum(&[windows[0].as_slice(), windows[1].as_slice()]);
        let graph = metric_graph([
            GraphSeries::new(read).ink(Paint::Accent).filled(),
            GraphSeries::new(write).ink(Paint::Desk(DeskPaint::Muted)),
        ])
        .end(metrics.chart_time as f64)
        .duration(duration(view))
        .maximum(maximum)
        .height(72.0)
        .detailed(true)
        .on_inspect(move |at: Option<f64>| inspected.set_if_modified(at));
        let age = match point {
            Some(point) => format!(
                "{}s ago",
                ((metrics.chart_time - point.at) as f64 / 1000.0)
                    .round()
                    .max(0.0) as i64
            ),
            None => "Now".to_owned(),
        };
        let rate = |prefix: &str, value: String, paint: Paint| -> Element {
            rolling_readout(TextSize::Heading, prefix, &value, paint)
        };
        rect()
            .tw(&tokens, &[flex_col(), gap(S2), w_full()])
            .child(DESK_TEXT_MEDIUM.label(&tokens, self.title))
            .child(
                rect()
                    .tw(&tokens, &[flex_row(), gap(S4), w_full(), grow_children()])
                    .child(rect().tw(&tokens, &[w_flex()]).child(rate(
                        read_prefix,
                        at(self.read),
                        Paint::Accent,
                    )))
                    .child(rect().tw(&tokens, &[w_flex()]).child(rate(
                        write_prefix,
                        at(self.write),
                        Paint::Desk(DeskPaint::Muted),
                    ))),
            )
            .child(graph)
            .child(spread(
                DESK_MICRO
                    .label(
                        &tokens,
                        if view.long {
                            "5 minutes ago"
                        } else {
                            "1 minute ago"
                        },
                    )
                    .into_element(),
                DESK_MICRO.label(&tokens, age).into_element(),
            ))
    }
}

/// `number(value, unit, digits)`.
fn number(value: Option<f64>, unit: &str, digits: usize) -> String {
    value.filter(|value| value.is_finite()).map_or_else(
        || readout::NONE.to_owned(),
        |value| format!("{value:.digits$}{unit}"),
    )
}

fn bytes(value: Option<f64>) -> String {
    value.map_or_else(|| readout::NONE.to_owned(), readout::format_bytes)
}

/// A section's heading: its glyph and its name.
fn header(icon: &str, title: &str) -> Element {
    let tokens = tokens_now();
    rect()
        .tw(
            &tokens,
            &[flex_row(), items(Align::Center), gap(S2), w_full()],
        )
        .child(
            symbolic_icon(icon.to_owned())
                .size(IconSize::Control)
                .colour(DeskPaint::Muted.color(&tokens)),
        )
        .child(DESK_SMALL_STRONG.label(&tokens, title.to_owned()))
        .into_element()
}

/// A label and its reading (`Reading`): the label on a third of the row, the reading right-aligned on the rest.
fn reading(label: &str, value: String, paint: Paint) -> Element {
    let tokens = tokens_now();
    rect()
        .tw(&tokens, &[flex_row(), gap(S2), w_full(), grow_children()])
        .child(
            rect()
                .tw(&tokens, &[w_flex()])
                .child(DESK_CAPTION.label(&tokens, label.to_owned())),
        )
        .child(
            rect()
                .tw(&tokens, &[w_flex(), flex_row(), justify(Align::End)])
                .child(
                    TextStyle {
                        tabular: true,
                        ..DESK_CAPTION
                    }
                    .label_in_paint(&tokens, value, paint),
                ),
        )
        .into_element()
}

/// A thin bar for a fraction (`Meter`): 3 px, in the hover colour with the used part over it.
fn meter(fraction: f64) -> Element {
    let tokens = tokens_now();
    let fraction = fraction.clamp(0.0, 1.0);
    // ui-lint: allow(the meter is 3 px high in HardwareDetails.qml and its used part is a share of the row's width)
    rect()
        .height(Size::px(3.0))
        .tw(
            &tokens,
            &[
                w_full(),
                rounded(Radius::Mark),
                bg(Paint::Desk(DeskPaint::Hover)),
            ],
        )
        .child(
            // ui-lint: allow(the used part is the share of the meter's width the reading says)
            rect()
                .width(Size::percent((fraction * 100.0) as f32))
                .height(Size::fill())
                .tw(
                    &tokens,
                    &[
                        rounded(Radius::Mark),
                        bg(usage_paint(Some(fraction * 100.0), Paint::Accent)),
                    ],
                ),
        )
        .into_element()
}

fn gpu_section(hardware: Option<&Hardware>) -> Element {
    let tokens = tokens_now();
    let gpus: &[Gpu] = hardware.map_or(&[], |hardware| hardware.gpus.as_slice());
    let mut column = rect()
        .tw(&tokens, &[flex_col(), gap(space::LIST_GAP), w_full()])
        .child(header("video-display-symbolic", "GPU"));
    if gpus.is_empty() {
        column = column.child(DESK_CAPTION.label(&tokens, "Unavailable"));
    }
    for gpu in gpus {
        let memory_share = match (gpu.memory_used, gpu.memory_total) {
            (Some(used), Some(total)) => percent(used, total),
            _ => None,
        };
        let text = Paint::Desk(DeskPaint::Text);
        column = column.child(
            rect()
                .tw(&tokens, &[flex_col(), gap(space::LIST_GAP), w_full()])
                .child(DESK_SMALL.label(&tokens, gpu.name.clone()))
                .child(reading(
                    "Usage",
                    number(gpu.busy_percent, "%", 0),
                    usage_paint(gpu.busy_percent, text),
                ))
                .child(reading(
                    "Temperature",
                    number(gpu.temperature, "\u{b0}C", 0),
                    text,
                ))
                .child(reading(
                    "VRAM",
                    format!("{} / {}", bytes(gpu.memory_used), bytes(gpu.memory_total)),
                    usage_paint(memory_share, text),
                ))
                .maybe_child(
                    memory_share
                        .filter(|_| gpu.memory_used.is_some())
                        .map(|share| meter(share / 100.0)),
                )
                .child(
                    rect()
                        .tw(&tokens, &[flex_col(), gap(space::LIST_GAP), w_full()])
                        .child(reading("Power", number(gpu.power_watts, " W", 1), text))
                        .child(reading("Clock", number(gpu.clock_mhz, " MHz", 0), text))
                        .child(reading("Fan", number(gpu.fan_rpm, " RPM", 0), text))
                        .child(reading(
                            "Driver",
                            if gpu.driver.is_empty() {
                                readout::NONE.to_owned()
                            } else {
                                gpu.driver.clone()
                            },
                            text,
                        ))
                        .child(reading("PCI", gpu.pci_address.clone(), text)),
                ),
        );
    }
    column.into_element()
}

fn storage_section(ctx: &Ctx, hardware: Option<&Hardware>) -> Element {
    let tokens = tokens_now();
    let volumes: &[Volume] = hardware.map_or(&[], |hardware| hardware.storage.as_slice());
    rect()
        .tw(&tokens, &[flex_col(), gap(space::LIST_GAP), w_full()])
        .child(header("drive-harddisk-symbolic", "Storage"))
        .children(volumes.iter().map(|volume| {
            StorageRow {
                ctx: ctx.clone(),
                volume: volume.clone(),
            }
            .into_element()
        }))
        .into_element()
}

/// One volume: how much is free and a meter, with the path and the total in a tooltip over the row
/// (`HardwareDetails.qml`: `storageHover`, `ShellTooltip`).
#[derive(Clone, PartialEq)]
struct StorageRow {
    ctx: Ctx,
    volume: Volume,
}

impl Component for StorageRow {
    fn render(&self) -> impl IntoElement {
        let tokens = tokens_now();
        let volume = &self.volume;
        let used = (volume.total > 0.0).then(|| (1.0 - volume.available / volume.total) * 100.0);
        let mut size = use_state(|| (0.0_f32, 0.0_f32));
        let actions = Rc::clone(self.ctx.actions());
        let leave = Rc::clone(&actions);
        let key = format!("storage:{}", volume.path);
        let tip = Tip::new(format!(
            "{} \u{b7} {} total",
            volume.path,
            readout::format_bytes(volume.total)
        ))
        .above()
        .timeout(Some(std::time::Duration::from_secs(8)));
        rect()
            .tw(&tokens, &[flex_col(), gap(space::READING_GAP), w_full()])
            .on_sized(move |event: Event<SizedEventData>| {
                size.set_if_modified((event.area.width(), event.area.height()));
            })
            .on_pointer_enter(move |event: Event<PointerEventData>| {
                // The row's own corner: where the pointer is in the surface less where it is in the row.
                let (surface, within) = (event.global_location(), event.element_location());
                let (width, height) = *size.peek();
                actions.row_tip(Some((
                    key.clone(),
                    AnchorRect {
                        x: (surface.x - within.x) as f32,
                        y: (surface.y - within.y) as f32,
                        width,
                        height,
                    },
                    tip.clone(),
                )));
            })
            .on_pointer_leave(move |_| leave.row_tip(None))
            .child(reading(
                if volume.path == "/" { "System" } else { "Home" },
                format!("{} free", readout::format_bytes(volume.available)),
                usage_paint(used, Paint::Desk(DeskPaint::Text)),
            ))
            .child(meter(used.unwrap_or(0.0) / 100.0))
    }
}
