//! What the metrics pill and its popup write for a reading (`SystemMetrics.qml`, `Metrics.qml`).
//!
//! Pure functions of the model's numbers, so the words and the rounding are tested without a root.

use crate::model::{Point, Sample};
use crate::monitor::Monitor;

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

/// The top of a graph for a monitor, or 0 for one that scales with its peak (`maximumFor`).
pub fn maximum(monitor: Monitor, logical_cpus: Option<usize>, peak: f64) -> f64 {
    match monitor {
        Monitor::Cpu | Monitor::Memory | Monitor::Swap => 100.0,
        Monitor::Temperature => 120.0,
        Monitor::Load => 1.0_f64.max(logical_cpus.unwrap_or(1) as f64).max(peak),
        _ => 0.0,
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

    #[test]
    fn usage_turns_to_warning_at_80_and_danger_at_95() {
        assert_eq!(usage(Some(79.9)), Usage::Normal);
        assert_eq!(usage(Some(80.0)), Usage::Warning);
        assert_eq!(usage(Some(95.0)), Usage::Danger);
        assert_eq!(usage(None), Usage::Normal);
    }
}
