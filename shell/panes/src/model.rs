//! What the system and calendar panes show, as state the roots read.
//!
//! Every value the monitor and the calendar take from a helper or another process is a plain struct here, held in a global
//! [`State`] of the plugin's thread. The roots of one plugin share these states: a write from a data source, a timer or an
//! event repaints every root that read it. [`Hub`] is the one place that writes them and wakes the shell.

use bingux_shell_host::LateWaker;
use bingux_ui::embed::view::State;

use crate::monitor::Monitor;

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

/// The live readings of the metrics pill and its popup.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Metrics {
    /// A fresh sample arrived in the last 5 seconds (`Metrics.available`).
    pub available: bool,
    pub sample: Option<Sample>,
    /// The hardware and process record of the feed, as it came.
    pub hardware: Option<Hardware>,
    pub history: Vec<Point>,
    /// The time the graphs end at, in milliseconds since the epoch (`chartTime`).
    pub chart_time: i64,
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

/// An input source (a keyboard layout) as the selector shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Source {
    /// `xkb`.
    pub kind: String,
    /// `us`, `gb+dvorak`.
    pub id: String,
    /// The two or three letters of the face.
    pub short_name: String,
    /// What the menu and the tooltip say ("English (US)").
    pub display_name: String,
}

/// What the metrics popup's Services page shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ServicesView {
    pub scope: crate::services::Scope,
    pub units: Vec<crate::services::Unit>,
    /// The list could not be read: a message takes the table's place.
    pub read_failed: bool,
    /// The last action failed: what it says and the line after it.
    pub action_error: String,
    pub action_detail: String,
    /// The confirmation of the last action that worked.
    pub status: String,
}

/// Every state the monitor and the calendar read.
#[derive(Clone, Copy)]
pub struct Model {
    pub metrics_view: State<crate::ui::metrics::View>,
    pub services: State<ServicesView>,
    /// What the last process action said (the line under the Processes table).
    pub process_note: State<String>,
    pub calendar: State<crate::calendar_state::View>,
    pub metrics: State<Metrics>,
    /// The monitors the metrics pill shows.
    pub monitors: State<Vec<Monitor>>,
    /// The installed applications, for the icon and name a process shows.
    pub applications: State<crate::applications::Applications>,
}

impl Model {
    /// The states, made on the plugin's thread.
    pub fn new(monitors: Vec<Monitor>) -> Self {
        Self {
            calendar: State::create_global(crate::calendar_state::View::opened(
                0,
                crate::calendar_state::Source::default(),
            )),
            metrics_view: State::create_global(crate::ui::metrics::View::default()),
            services: State::create_global(ServicesView::default()),
            process_note: State::create_global(String::new()),
            metrics: State::create_global(Metrics::default()),
            monitors: State::create_global(monitors),
            applications: State::create_global(crate::applications::Applications::default()),
        }
    }
}

/// The model, and the way to wake the shell after a write: what every data source holds.
#[derive(Clone)]
pub struct Hub {
    pub model: Model,
    wake: LateWaker,
}

impl Hub {
    /// `wake` is the late waker the plugin binds to its shell (`Shell::bind`).
    pub fn new(model: Model, wake: LateWaker) -> Self {
        Self { model, wake }
    }

    /// Asks the shell for a turn: the roots read what was written.
    pub fn wake(&self) {
        self.wake.wake();
    }
}
