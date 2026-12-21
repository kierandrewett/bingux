//! The `bingux-statusd` metrics feed (`metrics-v1.sock`): reading, checking and keeping its records.
//!
//! The socket is read on a worker thread that connects, reads one JSON record a line, and reconnects with a backoff of 250 ms
//! doubling to 5 s. A record that does not match the contract drops the connection, as does a feed that stops sampling for
//! five seconds. The plugin thread drains the worker's queue, checks nothing again, and keeps the last five minutes of samples.

use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

use bingux_shell_host::LateWaker;

use crate::wire::{self, Outbox};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::model::{Gpu, Hardware, Point, Process, Sample, Source, Volume};

/// How long a sample stays good (`Metrics.available`).
pub const FRESH: Duration = Duration::from_secs(5);
/// A record larger than this is not read (`ingest`).
const LARGEST_RECORD: usize = 8 * 1024 * 1024;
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
    /// The keyboard sources the desktop reports, and the current one; `None` when the service did not report desktop state.
    pub input: Option<Input>,
}

/// What the worker tells the plugin.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Record(Box<Record>),
    /// The connection is gone, was refused, or went stale: the feed is unavailable until a record arrives.
    Down,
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

fn source(value: &Value) -> Option<Source> {
    Some(Source {
        kind: text(value.get("type"), 128)?,
        id: text(value.get("id"), 128)?,
        short_name: text(value.get("shortName"), 128)?,
        display_name: text(value.get("displayName"), 128)?,
    })
}

/// The desktop state of a record: `Ok(None)` when it has none, `Err` when it has some that is wrong.
/// The keyboard sources of a record and the index of the current one.
type Input = (Vec<Source>, Option<usize>);

fn input_of(record: &Value) -> Result<Option<Input>, ()> {
    let Some(available) = record.get("desktopStateAvailable") else {
        return Ok(None);
    };
    if !available.is_boolean() {
        return Err(());
    }
    let list = record
        .get("inputSources")
        .and_then(Value::as_array)
        .filter(|list| list.len() <= 32)
        .ok_or(())?;
    let sources: Vec<Source> = list.iter().map(source).collect::<Option<_>>().ok_or(())?;
    let current = match record.get("currentInputSource") {
        None | Some(Value::Null) => None,
        Some(current) => Some(source(current).ok_or(())?),
    };
    for key in ["screenSharing", "microphoneInUse", "locationInUse"] {
        if !record.get(key).is_some_and(Value::is_boolean) {
            return Err(());
        }
    }
    if available.as_bool() != Some(true) {
        return Ok(Some((Vec::new(), None)));
    }
    let at = current.and_then(|current| sources.iter().position(|s| *s == current));
    Ok(Some((sources, at)))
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

/// Checks a line as the contract says and reads it. `None` when it does not match.
pub fn parse(line: &str) -> Option<Record> {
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
    let input = input_of(&record).ok()?;
    if let Some(captures) = record.get("microphoneCaptures")
        && (!captures.is_array() || !record.get("microphoneCapturesAvailable")?.is_boolean())
    {
        return None;
    }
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
    let hardware = match extra.get("hardware") {
        None => None,
        Some(hardware) => Some(hardware_of(hardware)?),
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
        input,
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

/// The socket's path, if the session has a runtime directory.
pub fn socket_path(runtime_dir: Option<&str>) -> Option<PathBuf> {
    runtime_dir
        .filter(|dir| !dir.is_empty())
        .map(|dir| PathBuf::from(dir).join("bingux/metrics-v1.sock"))
}

/// The worker's queue.
pub struct Feed {
    receiver: Receiver<Message>,
}

impl Feed {
    pub fn drain(&self) -> Vec<Message> {
        self.receiver.try_iter().collect()
    }
}

/// Starts the worker; it ends when the [`Feed`] is dropped.
pub fn start(path: Option<PathBuf>, wake: &LateWaker) -> Feed {
    let (sender, receiver) = wire::channel(wake);
    if let Some(path) = path {
        let _ = std::thread::Builder::new()
            .name("top-bar-metrics".to_owned())
            .spawn(move || work(&path, &sender));
    }
    Feed { receiver }
}

/// One connection's life: `false` when the plugin is gone.
fn session(path: &PathBuf, sender: &Outbox<Message>, backoff: &mut Duration) -> bool {
    let Ok(stream) = UnixStream::connect(path) else {
        return true;
    };
    let mut fresh = Instant::now();
    let mut last_sample: Option<i64> = None;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    loop {
        let left = FRESH
            .saturating_sub(fresh.elapsed())
            .max(Duration::from_millis(1));
        if reader.get_ref().set_read_timeout(Some(left)).is_err() {
            return true;
        }
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => return true,
            Ok(_) => {}
        }
        let Some(record) = parse(line.trim_end()) else {
            return true;
        };
        *backoff = Duration::from_millis(250);
        if record.sampled_at.is_none() || record.sampled_at != last_sample {
            last_sample = record.sampled_at;
            fresh = Instant::now();
        }
        if sender.send(Message::Record(Box::new(record))).is_err() {
            return false;
        }
    }
}

fn work(path: &PathBuf, sender: &Outbox<Message>) {
    let mut backoff = Duration::from_millis(250);
    loop {
        if !session(path, sender, &mut backoff) || sender.send(Message::Down).is_err() {
            return;
        }
        std::thread::sleep(backoff);
        backoff = (backoff * 2).min(FRESH);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"{"protocolVersion":1,"type":"metrics","cpuPercent":17.25,"memoryTotalBytes":1000,"memoryUsedBytes":500,"networkReceiveBytesPerSecond":null,"networkTransmitBytesPerSecond":62.5}"#;

    #[test]
    fn a_record_of_the_contract_is_read() {
        let record = parse(GOOD).expect("a record");
        assert_eq!(record.sample.cpu, Some(17.25));
        assert_eq!(record.sample.receive, None);
        assert_eq!(record.sample.send, Some(62.5));
        assert_eq!(record.input, None);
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
    }

    #[test]
    fn desktop_state_gives_the_keyboard_sources() {
        let text = GOOD.replace(
            "\"cpuPercent\"",
            r#""desktopStateAvailable":true,"screenSharing":false,"microphoneInUse":false,"locationInUse":false,"inputSources":[{"type":"xkb","id":"us","shortName":"EN","displayName":"English (US)"},{"type":"xkb","id":"fr","shortName":"FR","displayName":"French"}],"currentInputSource":{"type":"xkb","id":"fr","shortName":"FR","displayName":"French"},"cpuPercent""#,
        );
        let (sources, current) = parse(&text)
            .expect("a record")
            .input
            .expect("desktop state");
        assert_eq!(sources.len(), 2);
        assert_eq!(current, Some(1));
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
    fn the_socket_lives_in_the_runtime_directory() {
        assert_eq!(socket_path(None), None);
        assert_eq!(socket_path(Some("")), None);
        assert_eq!(
            socket_path(Some("/run/user/1000")),
            Some(PathBuf::from("/run/user/1000/bingux/metrics-v1.sock"))
        );
    }
}
