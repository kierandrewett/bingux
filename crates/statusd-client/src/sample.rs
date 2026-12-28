//! What a record of the metrics feed holds, as plain values.

/// One reading of the metrics feed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sample {
    pub cpu: Option<f64>,
    pub memory_total: u64,
    pub memory_used: u64,
    pub receive: Option<f64>,
    pub send: Option<f64>,
    pub temperature: Option<f64>,
    pub load1: Option<f64>,
    pub load5: Option<f64>,
    pub load15: Option<f64>,
    pub logical_cpus: Option<usize>,
    pub swap_used: Option<u64>,
    pub swap_total: Option<u64>,
    pub disk_read: Option<f64>,
    pub disk_write: Option<f64>,
    pub cores: Vec<(u32, Option<f64>)>,
}

/// A point of the history (`MetricsHistory.append`): the values the graphs plot.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Point {
    /// When it was taken, in milliseconds since the epoch.
    pub at: i64,
    pub cpu: Option<f64>,
    /// Percent of the memory used.
    pub memory: Option<f64>,
    pub memory_used: u64,
    pub receive: Option<f64>,
    pub send: Option<f64>,
    pub temperature: Option<f64>,
    pub load: Option<f64>,
    /// Percent of the swap used; 0 with no swap.
    pub swap: Option<f64>,
    pub swap_used: Option<u64>,
    pub swap_total: Option<u64>,
    pub disk_read: Option<f64>,
    pub disk_write: Option<f64>,
    pub cores: Vec<(u32, Option<f64>)>,
}

/// What the feed knows of the machine (`extra.hardware`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hardware {
    pub cpu_model: String,
    pub kernel: String,
    pub cpu_mhz: Option<f64>,
    pub uptime_seconds: Option<f64>,
    pub process_count: u64,
    pub gpus: Vec<Gpu>,
    pub storage: Vec<Volume>,
    pub processes: Vec<Process>,
    /// The instant the process list was sampled, for the table to reload only when it changed.
    pub processes_sampled_at: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gpu {
    pub name: String,
    pub driver: String,
    pub pci_address: String,
    pub busy_percent: Option<f64>,
    pub memory_used: Option<f64>,
    pub memory_total: Option<f64>,
    pub temperature: Option<f64>,
    pub power_watts: Option<f64>,
    pub clock_mhz: Option<f64>,
    pub fan_rpm: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Volume {
    pub path: String,
    pub total: f64,
    pub available: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Process {
    pub pid: u32,
    pub name: String,
    pub command: String,
    /// The command line, one entry per argument; empty when it could not be read.
    pub argv: Vec<String>,
    pub cpu: f64,
    pub memory: f64,
    pub disk_read: f64,
    pub disk_write: f64,
    pub threads: u32,
    pub start_time: u64,
    pub user: String,
    /// The state letter of a process (`R`, `S`, `D`, `T`, `Z`, `I`).
    pub state: String,
}
