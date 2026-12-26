//! What the metrics pill and its popup write for a reading (`SystemMetrics.qml`, `Metrics.qml`).
//!
//! Pure functions of the model's numbers, so the words and the rounding are tested without a root.

use crate::metrics::Metrics;
use crate::monitor::Monitor;
use crate::sample::{Point, Sample};

/// What a missing reading is written as.
pub const NONE: &str = "\u{2014}";

/// `Metrics.formatBytes`: base 1024, units B K M G T, one decimal below 10 (and none for bytes).
pub fn format_bytes(bytes: f64) -> String {
    const UNITS: [&str; 5] = ["B", "K", "M", "G", "T"];
    let mut value = bytes;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if value >= 10.0 || unit == 0 {
        format!("{}{}", value.round() as i64, UNITS[unit])
    } else {
        format!("{value:.1}{}", UNITS[unit])
    }
}

/// `Metrics.formatRate`.
pub fn format_rate(bytes_per_second: Option<f64>) -> String {
    bytes_per_second.map_or_else(
        || "--".to_owned(),
        |rate| format!("{}/s", format_bytes(rate)),
    )
}

fn plottable(value: Option<f64>) -> Option<f64> {
    value.filter(|v| v.is_finite() && *v >= 0.0)
}

/// The number a monitor shows now, from the latest sample (`numericFor` without a point).
pub fn numeric(monitor: Monitor, sample: &Sample) -> Option<f64> {
    match monitor {
        Monitor::Cpu => sample.cpu,
        Monitor::Memory => Some(sample.memory_used as f64),
        Monitor::Receive => sample.receive,
        Monitor::Send => sample.send,
        Monitor::Temperature => sample.temperature,
        Monitor::Load => sample.load1,
        Monitor::Swap => sample.swap_used.map(|bytes| bytes as f64),
        Monitor::DiskRead => sample.disk_read,
        Monitor::DiskWrite => sample.disk_write,
    }
}

/// The number a monitor had at a history point (`numericFor` with a point).
pub fn numeric_at(monitor: Monitor, point: &Point) -> Option<f64> {
    match monitor {
        Monitor::Cpu => point.cpu,
        Monitor::Memory => Some(point.memory_used as f64),
        Monitor::Receive => point.receive,
        Monitor::Send => point.send,
        Monitor::Temperature => point.temperature,
        Monitor::Load => point.load,
        Monitor::Swap => point.swap_used.map(|bytes| bytes as f64),
        Monitor::DiskRead => point.disk_read,
        Monitor::DiskWrite => point.disk_write,
    }
}

/// What a reading is written as (`valueFor`). `swap_total` is the swap capacity the reading belongs to: with none the swap
/// says "Off".
pub fn text(monitor: Monitor, value: Option<f64>, swap_total: Option<u64>) -> String {
    let Some(value) = plottable(value) else {
        return NONE.to_owned();
    };
    match monitor {
        Monitor::Cpu => format!("{}%", value.round() as i64),
        Monitor::Temperature => format!("{}\u{b0}C", value.round() as i64),
        Monitor::Load => format!("{value:.2}"),
        Monitor::Memory => format_bytes(value),
        Monitor::Swap => {
            if swap_total == Some(0) {
                "Off".to_owned()
            } else {
                format_bytes(value)
            }
        }
        _ => format_rate(Some(value)),
    }
}

/// The value a monitor's graph plots at a history point (`point[name]`): percent for the memory and the swap.
pub fn plot(monitor: Monitor, point: &Point) -> Option<f64> {
    match monitor {
        Monitor::Cpu => point.cpu,
        Monitor::Memory => point.memory,
        Monitor::Receive => point.receive,
        Monitor::Send => point.send,
        Monitor::Temperature => point.temperature,
        Monitor::Load => point.load,
        Monitor::Swap => point.swap,
        Monitor::DiskRead => point.disk_read,
        Monitor::DiskWrite => point.disk_write,
    }
}

/// A reading's text split for a rolling number: the number, how many decimals it shows and what follows it. `None` for text
/// that is no number (a dash, `Off`).
pub fn split_value(text: &str) -> Option<(f64, usize, String)> {
    let end = text
        .char_indices()
        .find(|(_, c)| !c.is_ascii_digit() && *c != '.')
        .map_or(text.len(), |(at, _)| at);
    let (number, suffix) = text.split_at(end);
    let value = number.parse::<f64>().ok()?;
    let decimals = number
        .split_once('.')
        .map_or(0, |(_, fraction)| fraction.len());
    Some((value, decimals, suffix.to_owned()))
}

/// The short caption of a monitor in the bar.
pub fn caption(monitor: Monitor) -> &'static str {
    match monitor {
        Monitor::Cpu => "CPU",
        Monitor::Memory => "RAM",
        Monitor::Receive => "\u{2193}",
        Monitor::Send => "\u{2191}",
        Monitor::Temperature => "Temp",
        Monitor::Load => "Load",
        Monitor::Swap => "Swap",
        Monitor::DiskRead => "R",
        Monitor::DiskWrite => "W",
    }
}

/// The widest text the bar reserves for a monitor's value, so the pill never changes width as the number moves.
pub fn reserved(monitor: Monitor) -> &'static str {
    match monitor {
        Monitor::Cpu => "100%",
        Monitor::Memory | Monitor::Swap => "999G",
        Monitor::Receive | Monitor::Send | Monitor::DiskRead | Monitor::DiskWrite => "999M/s",
        Monitor::Temperature => "100\u{b0}C",
        Monitor::Load => "99.99",
    }
}

/// The title of a monitor on the customise page.
pub fn title(monitor: Monitor) -> &'static str {
    match monitor {
        Monitor::Cpu => "Processor",
        Monitor::Memory => "Memory",
        Monitor::Receive => "Network receive",
        Monitor::Send => "Network send",
        Monitor::Temperature => "CPU temperature",
        Monitor::Load => "System load (1m)",
        Monitor::Swap => "Swap",
        Monitor::DiskRead => "Disk reads",
        Monitor::DiskWrite => "Disk writes",
    }
}

/// How a graph's top is chosen (`maximumFor`, `History.rateMaximum`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scale {
    /// A fixed top: percentages, and the temperature.
    Fixed(f64),
    /// At least this, and the peak of the window when it is higher: the load.
    AtLeast(f64),
    /// The next power of two above the window's peak, at least 1024: the rates.
    Rate,
}

/// The scale of a monitor's graph.
pub fn scale(monitor: Monitor, logical_cpus: Option<usize>) -> Scale {
    match monitor {
        Monitor::Cpu | Monitor::Memory | Monitor::Swap => Scale::Fixed(100.0),
        Monitor::Temperature => Scale::Fixed(120.0),
        Monitor::Load => Scale::AtLeast(1.0_f64.max(logical_cpus.unwrap_or(1) as f64)),
        _ => Scale::Rate,
    }
}

/// The top of a graph for a monitor, or 0 for one that scales with its peak (`maximumFor`).
pub fn maximum(monitor: Monitor, logical_cpus: Option<usize>, peak: f64) -> f64 {
    match scale(monitor, logical_cpus) {
        Scale::Fixed(top) => top,
        Scale::AtLeast(floor) => floor.max(peak),
        Scale::Rate => 0.0,
    }
}

/// The sparkline of a readout shows once the history spans this long (`SystemMetrics.qml`: `miniChart.visible`).
pub const GRAPH_AFTER_MS: i64 = 10_000;

/// Everything the bar draws of one monitor: the caption, the words of the value, the points of its sparkline.
#[derive(Clone, Debug, PartialEq)]
pub struct Readout {
    pub caption: &'static str,
    /// The value as written (`valueFor`), or a dash while the feed is unavailable.
    pub value: String,
    /// The widest the value can be written, so that the pill never changes width as the number moves.
    pub reserved: &'static str,
    /// The value split for a rolling number ([`split_value`]); `None` for a dash or `Off`.
    pub number: Option<(f64, usize, String)>,
    /// `(time in ms, plotted value)`, oldest first, for the graph.
    pub points: Vec<(f64, Option<f64>)>,
    /// The time the graph ends at, in milliseconds since the epoch.
    pub end: f64,
    /// The history is long enough to draw the graph.
    pub graph: bool,
    pub scale: Scale,
    /// The line is drawn in the accent, not the text colour (the processor and the download).
    pub accent: bool,
}

/// What the bar draws of `monitor` from the readings in `metrics` (`SystemMetrics.qml`: `Readout`).
pub fn readout_of(monitor: Monitor, metrics: &Metrics) -> Readout {
    let sample = metrics.sample.as_ref().filter(|_| metrics.available);
    let value = sample.and_then(|sample| numeric(monitor, sample));
    let swap_total = sample.and_then(|sample| sample.swap_total);
    let written = text(monitor, value, swap_total);
    let graph = metrics
        .history
        .first()
        .is_some_and(|first| metrics.chart_time - first.at >= GRAPH_AFTER_MS);
    Readout {
        caption: caption(monitor),
        number: split_value(&written),
        value: written,
        reserved: reserved(monitor),
        points: metrics
            .history
            .iter()
            .map(|point| (point.at as f64, plot(monitor, point)))
            .collect(),
        end: metrics.chart_time as f64,
        graph,
        scale: scale(monitor, sample.and_then(|sample| sample.logical_cpus)),
        accent: matches!(monitor, Monitor::Cpu | Monitor::Receive),
    }
}

/// Whether the machine gives a reading of this monitor (`supported`): the sensors are optional, the rest always are.
pub fn supported(monitor: Monitor, sample: Option<&Sample>) -> bool {
    !matches!(
        monitor,
        Monitor::Temperature
            | Monitor::Load
            | Monitor::Swap
            | Monitor::DiskRead
            | Monitor::DiskWrite
    ) || sample.is_some_and(|sample| numeric(monitor, sample).is_some())
}

/// The tooltip's second line (`description`): `CPU 100% · RAM 5% · ↓ 0B/s · ↑ 0B/s`, or that usage is not available.
pub fn description(available: bool, sample: Option<&Sample>) -> String {
    let Some(sample) = sample.filter(|_| available) else {
        return "Usage unavailable".to_owned();
    };
    let memory = if sample.memory_total > 0 {
        (sample.memory_used as f64 / sample.memory_total as f64).clamp(0.0, 1.0)
    } else {
        0.0
    };
    format!(
        "CPU {} \u{b7} RAM {}% \u{b7} \u{2193} {} \u{b7} \u{2191} {}",
        text(Monitor::Cpu, sample.cpu, None),
        (memory * 100.0).round() as i64,
        text(Monitor::Receive, sample.receive, None),
        text(Monitor::Send, sample.send, None),
    )
}

/// The colour class of a usage in percent (`Theme.usageColor`): the text colour, a warning from 80 and a danger from 95.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Usage {
    Normal,
    Warning,
    Danger,
}

pub fn usage(percent: Option<f64>) -> Usage {
    match percent {
        Some(p) if p >= 95.0 => Usage::Danger,
        Some(p) if p >= 80.0 => Usage::Warning,
        _ => Usage::Normal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_are_written_in_base_1024_with_a_decimal_below_ten() {
        assert_eq!(format_bytes(0.0), "0B");
        assert_eq!(format_bytes(1023.0), "1023B");
        assert_eq!(format_bytes(1536.0), "1.5K");
        assert_eq!(format_bytes(10.0 * 1024.0), "10K");
        assert_eq!(format_bytes(5.0 * 1024.0 * 1024.0 * 1024.0), "5.0G");
        assert_eq!(format_bytes(2.0 * 1024f64.powi(5)), "2048T");
    }

    #[test]
    fn a_missing_reading_is_a_dash_and_a_missing_rate_is_two_hyphens() {
        assert_eq!(text(Monitor::Cpu, None, None), NONE);
        assert_eq!(text(Monitor::Cpu, Some(-1.0), None), NONE);
        assert_eq!(text(Monitor::Cpu, Some(f64::NAN), None), NONE);
        assert_eq!(format_rate(None), "--");
    }

    #[test]
    fn each_monitor_writes_its_own_form() {
        assert_eq!(text(Monitor::Cpu, Some(99.6), None), "100%");
        assert_eq!(text(Monitor::Temperature, Some(61.4), None), "61\u{b0}C");
        assert_eq!(text(Monitor::Load, Some(0.456), None), "0.46");
        assert_eq!(text(Monitor::Receive, Some(2048.0), None), "2.0K/s");
        assert_eq!(
            text(Monitor::Memory, Some(8.0 * 1024.0 * 1024.0 * 1024.0), None),
            "8.0G"
        );
    }

    #[test]
    fn a_swap_of_zero_bytes_is_off() {
        assert_eq!(text(Monitor::Swap, Some(0.0), Some(0)), "Off");
        assert_eq!(text(Monitor::Swap, Some(0.0), Some(1024)), "0B");
    }

    #[test]
    fn the_tooltip_line_lists_cpu_memory_and_the_rates() {
        let sample = Sample {
            cpu: Some(100.0),
            memory_total: 1000,
            memory_used: 50,
            receive: Some(0.0),
            send: Some(0.0),
            ..Sample::default()
        };
        assert_eq!(
            description(true, Some(&sample)),
            "CPU 100% \u{b7} RAM 5% \u{b7} \u{2193} 0B/s \u{b7} \u{2191} 0B/s"
        );
        assert_eq!(description(false, Some(&sample)), "Usage unavailable");
        assert_eq!(description(true, None), "Usage unavailable");
    }

    #[test]
    fn sensors_that_the_machine_lacks_are_not_offered() {
        let sample = Sample::default();
        assert!(supported(Monitor::Cpu, Some(&sample)));
        assert!(!supported(Monitor::Temperature, Some(&sample)));
        assert!(!supported(Monitor::Load, None));
        let with_load = Sample {
            load1: Some(0.5),
            ..Sample::default()
        };
        assert!(supported(Monitor::Load, Some(&with_load)));
    }

    #[test]
    fn load_scales_to_the_processors_or_its_peak() {
        assert_eq!(maximum(Monitor::Load, Some(8), 3.0), 8.0);
        assert_eq!(maximum(Monitor::Load, Some(8), 12.0), 12.0);
        assert_eq!(maximum(Monitor::Load, None, 0.0), 1.0);
        assert_eq!(maximum(Monitor::Receive, None, 0.0), 0.0);
    }

    fn feed(cpu: f64, seconds: i64) -> Metrics {
        let sample = Sample {
            cpu: Some(cpu),
            memory_total: 1000,
            memory_used: 500,
            logical_cpus: Some(4),
            ..Sample::default()
        };
        let history = (0..=seconds)
            .map(|second| Point {
                at: second * 1000,
                cpu: Some(cpu),
                memory: Some(50.0),
                ..Point::default()
            })
            .collect();
        Metrics {
            available: true,
            sample: Some(sample),
            hardware: None,
            history,
            chart_time: seconds * 1000,
        }
    }

    #[test]
    fn a_readout_carries_the_words_the_points_and_the_scale_of_its_monitor() {
        let metrics = feed(37.4, 30);
        let cpu = readout_of(Monitor::Cpu, &metrics);
        assert_eq!(cpu.caption, "CPU");
        assert_eq!(cpu.value, "37%");
        assert_eq!(cpu.reserved, "100%");
        assert_eq!(cpu.number, Some((37.0, 0, "%".to_owned())));
        assert_eq!(cpu.points.len(), 31);
        assert_eq!(cpu.points[30], (30_000.0, Some(37.4)));
        assert_eq!(cpu.end, 30_000.0);
        assert!(cpu.graph && cpu.accent);
        assert_eq!(cpu.scale, Scale::Fixed(100.0));
        let memory = readout_of(Monitor::Memory, &metrics);
        assert_eq!(memory.caption, "RAM");
        assert_eq!(memory.value, "500B");
        assert!(!memory.accent);
        assert_eq!(memory.points[0], (0.0, Some(50.0)));
        assert_eq!(
            readout_of(Monitor::Load, &metrics).scale,
            Scale::AtLeast(4.0)
        );
        assert_eq!(readout_of(Monitor::Receive, &metrics).scale, Scale::Rate);
    }

    #[test]
    fn the_graph_waits_for_ten_seconds_of_history() {
        assert!(!readout_of(Monitor::Cpu, &feed(10.0, 9)).graph);
        assert!(readout_of(Monitor::Cpu, &feed(10.0, 10)).graph);
        assert!(!readout_of(Monitor::Cpu, &Metrics::default()).graph);
    }

    #[test]
    fn an_unavailable_feed_writes_a_dash() {
        let mut metrics = feed(10.0, 30);
        metrics.available = false;
        let cpu = readout_of(Monitor::Cpu, &metrics);
        assert_eq!(cpu.value, NONE);
        assert_eq!(cpu.number, None);
    }

    #[test]
    fn usage_turns_to_warning_at_80_and_danger_at_95() {
        assert_eq!(usage(Some(79.9)), Usage::Normal);
        assert_eq!(usage(Some(80.0)), Usage::Warning);
        assert_eq!(usage(Some(95.0)), Usage::Danger);
        assert_eq!(usage(None), Usage::Normal);
    }
}
