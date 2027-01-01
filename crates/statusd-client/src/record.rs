//! A record of the feed: checking a line against the contract, reading it, and the history the samples make.

use serde_json::Value;

use crate::input::{self, Layouts};
use crate::sample::{Gpu, Hardware, Point, Process, Sample, Volume};

/// A record larger than this is not read (`Metrics.qml`: `ingest`).
pub const LARGEST_RECORD: usize = 8 * 1024 * 1024;
/// The history kept, in milliseconds, and its most points.
const WINDOW_MS: i64 = 300_000;
const MOST_POINTS: usize = 300;

/// A checked record.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub sample: Sample,
    pub hardware: Option<Hardware>,
    /// `extra.sampledAtMs`: two records of one sample carry the same number.
    pub sampled_at: Option<i64>,
    /// The keyboard layouts, when the record says the desktop state is available and lists them validly; a malformed list is
    /// `None`, and the rest of the record is read all the same.
    pub layouts: Option<Layouts>,
}

fn number(value: &Value) -> Option<f64> {
    value.as_f64().filter(|n| n.is_finite())
}

fn optional(value: Option<&Value>) -> Option<Option<f64>> {
    match value {
        None | Some(Value::Null) => Some(None),
        Some(value) => number(value).map(Some),
    }
}

fn non_negative(value: Option<&Value>) -> Option<Option<f64>> {
    optional(value).filter(|n| n.is_none_or(|n| n >= 0.0))
}

fn text(value: Option<&Value>, longest: usize) -> Option<String> {
    let text = value?.as_str()?;
    (text.len() <= longest).then(|| text.to_owned())
}

fn hardware_of(value: &Value) -> Option<Hardware> {
    let string = |key: &str| text(value.get(key), 4096);
    let count = |key: &str| {
        number(value.get(key)?)
            .filter(|n| *n >= 0.0)
            .map(|n| n as u64)
    };
    let gpus = value
        .get("gpus")?
        .as_array()
        .filter(|list| list.len() <= 8)?
        .iter()
        .map(|gpu| {
            let opt = |key: &str| non_negative(gpu.get(key));
            Some(Gpu {
                name: text(gpu.get("name"), 4096)?,
                driver: text(gpu.get("driver"), 4096)?,
                pci_address: text(gpu.get("pciAddress"), 4096)?,
                busy_percent: opt("busyPercent")?,
                memory_used: opt("memoryUsedBytes")?,
                memory_total: opt("memoryTotalBytes")?,
                temperature: opt("temperatureCelsius")?,
                power_watts: opt("powerWatts")?,
                clock_mhz: opt("clockMhz")?,
                fan_rpm: opt("fanRpm")?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let storage = value
        .get("storage")?
        .as_array()
        .filter(|list| list.len() <= 2)?
        .iter()
        .map(|volume| {
            Some(Volume {
                path: text(volume.get("path"), 4096)?,
                total: number(volume.get("totalBytes")?).filter(|n| *n >= 0.0)?,
                available: number(volume.get("availableBytes")?).filter(|n| *n >= 0.0)?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let processes = value
        .get("processes")?
        .as_array()
        .filter(|list| list.len() <= 8192)?
        .iter()
        .map(|process| {
            Some(Process {
                pid: u32::try_from(number(process.get("pid")?).filter(|n| *n >= 0.0)? as u64)
                    .ok()?,
                name: text(process.get("name"), 4096)?,
                command: text(process.get("executable"), 4096).unwrap_or_default(),
                argv: process
                    .get("argv")
                    .and_then(Value::as_array)
                    .map(|list| {
                        list.iter()
                            .take(512)
                            .filter_map(|arg| text(Some(arg), 8192))
                            .collect()
                    })
                    .unwrap_or_default(),
                cpu: non_negative(process.get("cpuPercent"))?.unwrap_or(0.0),
                memory: number(process.get("memoryBytes")?).filter(|n| *n >= 0.0)?,
                disk_read: 0.0,
                disk_write: 0.0,
                threads: number(process.get("threads")?).filter(|n| *n >= 0.0)? as u32,
                start_time: number(process.get("startTime")?)
                    .filter(|n| *n >= 0.0)
                    .unwrap_or(0.0) as u64,
                user: String::new(),
                state: text(process.get("state"), 64).unwrap_or_default(),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    count("processCount")?;
    count("runningProcesses")?;
    count("threads")?;
    Some(Hardware {
        cpu_model: string("cpuModel")?,
        kernel: string("kernel")?,
        cpu_mhz: non_negative(value.get("cpuMhz"))?,
        uptime_seconds: non_negative(value.get("uptimeSeconds"))?,
        process_count: count("processCount")?,
        gpus,
        storage,
        processes,
        processes_sampled_at: value
            .get("processesSampledAtMs")
            .and_then(number)
            .map(|n| n as i64),
    })
}

/// How much of a record a reader keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detail {
    /// The readings and the layouts only: the hardware and process lists are neither checked nor kept.
    Readings,
    /// The record whole.
    Everything,
}

/// Checks a line as the contract says and reads it whole. `None` when it does not match.
pub fn parse(line: &str) -> Option<Record> {
    parse_with(line, Detail::Everything)
}

/// Checks a line as the contract says and reads as much of it as `detail` says. `None` when it does not match.
pub fn parse_with(line: &str, detail: Detail) -> Option<Record> {
    if line.len() > LARGEST_RECORD {
        return None;
    }
    let record: Value = serde_json::from_str(line).ok()?;
    if record.get("protocolVersion")?.as_i64() != Some(1)
        || record.get("type")?.as_str() != Some("metrics")
    {
        return None;
    }
    let cpu = optional(record.get("cpuPercent"))?;
    if cpu.is_some_and(|cpu| !(0.0..=100.0).contains(&cpu)) {
        return None;
    }
    let total = number(record.get("memoryTotalBytes")?).filter(|n| *n >= 0.0)?;
    let used = number(record.get("memoryUsedBytes")?).filter(|n| *n >= 0.0)?;
    if used > total {
        return None;
    }
    let receive = optional(record.get("networkReceiveBytesPerSecond"))?;
    let send = optional(record.get("networkTransmitBytesPerSecond"))?;
    if let Some(captures) = record.get("microphoneCaptures")
        && (!captures.is_array() || !record.get("microphoneCapturesAvailable")?.is_boolean())
    {
        return None;
    }
    // The layouts are the bar's keyboard selector's, not the readings': a malformed list leaves the selector out and the record
    // still gives its readings, so a bad layout field cannot take the monitor pill or the popup away.
    let layouts = input::layouts_of(&record).flatten();
    let empty = Value::Object(serde_json::Map::new());
    let extra = match record.get("extra") {
        None => &empty,
        Some(extra) if extra.is_object() => extra,
        Some(_) => return None,
    };
    let mut cores = Vec::new();
    if let Some(list) = extra.get("cpuCores") {
        let list = list.as_array().filter(|list| list.len() <= 256)?;
        for core in list {
            let id = core.get("id")?.as_u64()?;
            let usage = optional(core.get("usage"))?;
            if usage.is_some_and(|u| !(0.0..=100.0).contains(&u)) {
                return None;
            }
            let id = u32::try_from(id).ok()?;
            if cores.iter().any(|(other, _)| *other == id) {
                return None;
            }
            cores.push((id, usage));
        }
    }
    // A reader that draws only the readings does not check or keep the daemon's hardware and process lists.
    let hardware = match extra.get("hardware") {
        Some(hardware) if detail == Detail::Everything => Some(hardware_of(hardware)?),
        _ => None,
    };
    let key = |name: &str| non_negative(extra.get(name));
    let sample = Sample {
        cpu,
        memory_total: total as u64,
        memory_used: used as u64,
        receive,
        send,
        temperature: key("cpuTemperatureCelsius")?,
        load1: key("load1")?,
        load5: key("load5")?,
        load15: key("load15")?,
        logical_cpus: key("logicalCpus")?.map(|n| n as usize),
        swap_used: key("swapUsedBytes")?.map(|n| n as u64),
        swap_total: key("swapTotalBytes")?.map(|n| n as u64),
        disk_read: key("diskReadBytesPerSecond")?,
        disk_write: key("diskWriteBytesPerSecond")?,
        cores,
    };
    Some(Record {
        sample,
        hardware,
        sampled_at: extra.get("sampledAtMs").and_then(number).map(|n| n as i64),
        layouts,
    })
}

/// The point a sample makes in the history (`MetricsHistory.append`).
pub fn point_of(sample: &Sample, at: i64) -> Point {
    Point {
        at,
        cpu: sample.cpu,
        memory: (sample.memory_total > 0)
            .then(|| sample.memory_used as f64 / sample.memory_total as f64 * 100.0),
        memory_used: sample.memory_used,
        receive: sample.receive,
        send: sample.send,
        temperature: sample.temperature,
        load: sample.load1,
        swap: match sample.swap_total {
            Some(total) if total > 0 => {
                Some(sample.swap_used.unwrap_or(0) as f64 / total as f64 * 100.0)
            }
            Some(_) => Some(0.0),
            None => None,
        },
        swap_used: sample.swap_used,
        swap_total: sample.swap_total,
        disk_read: sample.disk_read,
        disk_write: sample.disk_write,
        cores: sample.cores.clone(),
    }
}

/// Appends `point` and drops what is older than five minutes, or more than 300 points back.
pub fn append(history: &[Point], point: Point) -> Vec<Point> {
    let at = point.at;
    let mut kept: Vec<Point> = history
        .iter()
        .filter(|entry| entry.at > at - WINDOW_MS && entry.at < at)
        .cloned()
        .collect();
    let excess = kept.len().saturating_sub(MOST_POINTS - 1);
    kept.drain(..excess);
    kept.push(point);
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `tests/desktop/bxdesktop/metricsfeed.py` serves, which has the shape the daemon writes: the fixed fields, then
    /// `extra` with the sensors, the cores and the hardware.
    const RECORDED: &str = r#"{"protocolVersion":1,"type":"metrics","cpuPercent":100.0,"memoryTotalBytes":8589934592,"memoryUsedBytes":858993459,"networkReceiveBytesPerSecond":0,"networkTransmitBytesPerSecond":0,"extra":{"sampledAtMs":7,"logicalCpus":4,"cpuCores":[{"id":0,"usage":100.0},{"id":1,"usage":100.0}],"load1":0.5,"load5":0.4,"load15":0.3,"swapUsedBytes":0,"swapTotalBytes":2147483648,"diskReadBytesPerSecond":0,"diskWriteBytesPerSecond":0,"hardware":{"cpuModel":"Test CPU","kernel":"Linux test","cpuMhz":3000,"uptimeSeconds":3600,"processCount":2,"runningProcesses":1,"threads":6,"gpus":[],"storage":[{"path":"/","totalBytes":107374182400,"availableBytes":64424509440}],"processes":[{"pid":100,"name":"gnoblin","executable":"/usr/bin/gnoblin","cpuPercent":12.5,"memoryBytes":325058560,"threads":3,"startTime":1000,"state":"R"}],"processesSampledAtMs":7}}}"#;
    /// The shortest record the contract allows.
    const GOOD: &str = r#"{"protocolVersion":1,"type":"metrics","cpuPercent":17.25,"memoryTotalBytes":1000,"memoryUsedBytes":500,"networkReceiveBytesPerSecond":null,"networkTransmitBytesPerSecond":62.5}"#;

    #[test]
    fn a_record_of_the_contract_is_read() {
        let record = parse(GOOD).expect("a record");
        assert_eq!(record.sample.cpu, Some(17.25));
        assert_eq!(record.sample.memory_used, 500);
        assert_eq!(record.sample.receive, None);
        assert_eq!(record.sample.send, Some(62.5));
        assert_eq!(record.sampled_at, None);
        assert_eq!(record.layouts, None);
    }

    #[test]
    fn a_recorded_record_gives_the_sample_the_cores_and_the_hardware() {
        let record = parse(RECORDED).expect("a record");
        assert_eq!(record.sample.cpu, Some(100.0));
        assert_eq!(record.sample.memory_total, 8 * 1024 * 1024 * 1024);
        assert_eq!(record.sample.logical_cpus, Some(4));
        assert_eq!(record.sample.cores, [(0, Some(100.0)), (1, Some(100.0))]);
        assert_eq!(record.sample.swap_total, Some(2 * 1024 * 1024 * 1024));
        assert_eq!(record.sampled_at, Some(7));
        let hardware = record.hardware.expect("hardware");
        assert_eq!(hardware.cpu_model, "Test CPU");
        assert_eq!(hardware.processes.len(), 1);
        assert_eq!(hardware.processes[0].name, "gnoblin");
        assert_eq!(hardware.storage[0].path, "/");
    }

    #[test]
    fn a_reader_of_the_readings_keeps_no_hardware_and_does_not_check_it() {
        let readings = parse_with(RECORDED, Detail::Readings).expect("a record");
        let whole = parse(RECORDED).expect("a record");
        assert_eq!(readings.hardware, None);
        assert_eq!(readings.sample, whole.sample);
        assert_eq!(readings.sampled_at, whole.sampled_at);
        let broken = RECORDED.replace("\"cpuModel\":\"Test CPU\"", "\"cpuModel\":5");
        assert!(parse(&broken).is_none(), "the whole record checks it");
        assert!(parse_with(&broken, Detail::Readings).is_some());
    }

    #[test]
    fn a_record_with_the_desktop_state_carries_its_layouts() {
        let line = GOOD.replace(
            "\"networkTransmitBytesPerSecond\":62.5",
            "\"networkTransmitBytesPerSecond\":62.5,\"desktopStateAvailable\":true,\"inputSources\":[{\"type\":\"xkb\",\"id\":\"gb\",\"shortName\":\"en\",\"displayName\":\"English (UK)\"}],\"currentInputSource\":{\"type\":\"xkb\",\"id\":\"gb\",\"shortName\":\"en\",\"displayName\":\"English (UK)\"}",
        );
        let layouts = parse(&line).expect("a record").layouts.expect("layouts");
        assert_eq!(layouts.current, Some(0));
        assert_eq!(layouts.sources[0].display_name, "English (UK)");
    }

    #[test]
    fn a_malformed_layout_list_costs_the_layouts_and_nothing_else() {
        let tail = "\"networkTransmitBytesPerSecond\":62.5";
        for bad in [
            "\"desktopStateAvailable\":true,\"inputSources\":\"none\",\"currentInputSource\":null",
            "\"desktopStateAvailable\":true,\"inputSources\":[{\"type\":\"xkb\"}],\"currentInputSource\":null",
            "\"desktopStateAvailable\":\"yes\"",
            "\"desktopStateAvailable\":true",
        ] {
            let line = GOOD.replace(tail, &format!("{tail},{bad}"));
            let record = parse(&line).expect("the readings are good");
            assert_eq!(record.layouts, None, "{bad}");
            assert_eq!(record.sample.cpu, Some(17.25));
        }
    }

    #[test]
    fn a_record_against_the_contract_is_refused() {
        assert!(parse("not json").is_none());
        assert!(parse(&GOOD.replace("\"protocolVersion\":1", "\"protocolVersion\":2")).is_none());
        assert!(parse(&GOOD.replace("17.25", "101")).is_none());
        assert!(
            parse(&GOOD.replace("\"memoryUsedBytes\":500", "\"memoryUsedBytes\":5000")).is_none()
        );
        assert!(parse(&GOOD.replace("\"metrics\"", "\"other\"")).is_none());
        assert!(
            parse(&GOOD.replace("\"cpuPercent\":17.25", "\"cpuPercent\":\"high\"")).is_none(),
            "a string is no percentage"
        );
        assert!(
            parse(&RECORDED.replace("\"id\":1,\"usage\":100.0", "\"id\":0,\"usage\":100.0"))
                .is_none(),
            "two cores of one id"
        );
        assert!(parse(&" ".repeat(LARGEST_RECORD + 1)).is_none());
    }

    #[test]
    fn history_keeps_five_minutes_and_three_hundred_points() {
        let sample = parse(GOOD).expect("a record").sample;
        let mut history = Vec::new();
        for second in 0..400 {
            history = append(&history, point_of(&sample, second * 1000));
        }
        assert_eq!(history.len(), 300);
        assert_eq!(history.last().map(|p| p.at), Some(399_000));
        let late = append(&history, point_of(&sample, 1_000_000));
        assert_eq!(late.len(), 1, "everything older than five minutes goes");
    }

    #[test]
    fn swap_is_a_percentage_and_zero_without_swap() {
        let mut sample = parse(GOOD).expect("a record").sample;
        assert_eq!(point_of(&sample, 0).swap, None);
        sample.swap_total = Some(0);
        assert_eq!(point_of(&sample, 0).swap, Some(0.0));
        sample.swap_total = Some(200);
        sample.swap_used = Some(50);
        assert_eq!(point_of(&sample, 0).swap, Some(25.0));
    }

    #[test]
    fn memory_is_a_percentage_of_the_total() {
        let sample = parse(GOOD).expect("a record").sample;
        assert_eq!(point_of(&sample, 0).memory, Some(50.0));
    }
}
