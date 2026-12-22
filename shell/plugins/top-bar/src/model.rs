//! What the bar shows, as state the roots read.
//!
//! Every value the QML bar took from a service, a helper or another process is a plain struct here, held in a global
//! [`State`] of the plugin's thread. The bar and its popups are separate roots in one process, so they share these states: a
//! write from a data source, a timer or an event repaints every root that read it. [`Hub`] is the one place that writes them and
//! wakes the shell; the sources never touch a root.

use std::cell::RefCell;
use std::rc::Rc;

use bingux_shell_host::Waker;
use bingux_ui::desktop::AnchorRect;
use bingux_ui::embed::view::State;

use crate::config::{Config, Monitor};
use crate::ui::Tip;

/// The date and the time as the bar writes them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Clock {
    /// `ddd d MMM`.
    pub date: String,
    /// `hh:mm`, or `hh:mm:ss` with seconds.
    pub time: String,
    /// The instant they stand for, in milliseconds since the epoch: what a rolling digit compares.
    pub stamp_ms: i64,
}

/// The link the network indicator shows (`SystemIndicators.updateNetworkState`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Link {
    /// No answer yet or the query failed: the indicator is not shown.
    #[default]
    Unknown,
    /// Nothing is connected: not shown.
    Offline,
    Wifi,
    Wired,
    Vpn,
    /// Connected by something else.
    Other,
}

impl Link {
    /// The icon of the indicator.
    pub fn icon(self) -> &'static str {
        match self {
            Self::Wifi => "network-wireless-signal-excellent-symbolic",
            Self::Wired => "network-wired-symbolic",
            Self::Vpn => "network-vpn-symbolic",
            Self::Other => "network-transmit-receive-symbolic",
            Self::Unknown | Self::Offline => "network-offline-symbolic",
        }
    }

    /// Whether the indicator is shown.
    pub fn shown(self) -> bool {
        !matches!(self, Self::Unknown | Self::Offline)
    }

    /// What assistive technology reads.
    pub fn label(self) -> &'static str {
        match self {
            Self::Wifi => "Wireless network connected",
            Self::Wired => "Wired network connected",
            Self::Vpn => "VPN connected",
            Self::Other => "Network connected",
            Self::Offline => "No network connection",
            Self::Unknown => "Network status unavailable",
        }
    }
}

/// The default sound output.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sound {
    /// A default output exists and is ready.
    pub available: bool,
    pub muted: bool,
    /// 0 to 1.
    pub volume: f64,
}

impl Sound {
    /// Whether the audio indicator is shown: ready, not muted, above 1 %.
    pub fn shown(&self) -> bool {
        self.available && !self.muted && self.volume > 0.01
    }

    /// `audioIconName`.
    pub fn icon(&self) -> &'static str {
        if !self.available || self.muted || self.volume <= 0.01 {
            "audio-volume-muted-symbolic"
        } else if self.volume < 0.34 {
            "audio-volume-low-symbolic"
        } else if self.volume < 0.67 {
            "audio-volume-medium-symbolic"
        } else {
            "audio-volume-high-symbolic"
        }
    }
}

/// What the battery is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Charge {
    #[default]
    Other,
    Charging,
    Discharging,
    Full,
}

/// The laptop battery.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Battery {
    /// A battery exists and is ready.
    pub present: bool,
    /// 0 to 100.
    pub percentage: f64,
    pub charge: Charge,
}

impl Battery {
    /// `batteryIconName`: the charge rounded to the nearest ten, the bolt version while charging, the tick version when full.
    pub fn icon(&self) -> String {
        if !self.present {
            return "battery-missing-symbolic".to_owned();
        }
        if self.charge == Charge::Full {
            return "battery-level-100-charged-symbolic".to_owned();
        }
        let level = (((self.percentage.round()) / 10.0).round() as i64 * 10).clamp(0, 100);
        let bolt = if self.charge == Charge::Charging {
            "-charging"
        } else {
            ""
        };
        format!("battery-level-{level}{bolt}-symbolic")
    }
}

/// One of the extra indicators of the controls pill (`extraIndicators`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extra {
    /// The icon of the indicator; kept when it goes so that it fades out with its own glyph.
    pub icon: String,
    /// Whether it is drawn.
    pub active: bool,
    /// What it says.
    pub label: String,
}

/// The state of the controls pill's indicators.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Indicators {
    pub link: Link,
    pub sound: Sound,
    pub battery: Battery,
    /// Bluetooth: the adapter is on, with this many devices connected.
    pub bluetooth: Option<usize>,
    pub microphone: Extra,
    pub vpn: Extra,
    pub dnd: Extra,
    pub night_light: Extra,
    pub power: Extra,
    pub awake: Extra,
}

impl Indicators {
    /// The labels of the extra indicators that are on, one a line (`extraStatusDescription`).
    pub fn description(&self) -> String {
        [
            &self.microphone,
            &self.vpn,
            &self.dnd,
            &self.night_light,
            &self.power,
            &self.awake,
        ]
        .into_iter()
        .filter(|extra| extra.active)
        .map(|extra| extra.label.as_str())
        .collect::<Vec<_>>()
        .join("\n")
    }
}

/// One application that holds a capture, for a tooltip's rows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CaptureApp {
    /// The application's name.
    pub name: String,
    /// Its icon name.
    pub icon: String,
    /// What it captures from (a device).
    pub detail: String,
}

/// The microphone and camera state of the privacy indicators.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Privacy {
    /// The Privacy service answers.
    pub available: bool,
    pub microphone: bool,
    pub camera: bool,
    /// The applications recording from a microphone (`Audio.streams`, input direction).
    pub microphone_apps: Vec<CaptureApp>,
}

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

/// The keyboard layouts and the one in use.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Keyboard {
    /// The compositor lists its sources: the selector is drawn at all.
    pub available: bool,
    pub sources: Vec<Source>,
    pub current: Option<usize>,
    /// A selection is under way: the selector takes no input.
    pub busy: bool,
    /// "Could not change keyboard layout", after a failed selection.
    pub error: bool,
}

/// One icon of the tray.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrayItem {
    /// The item's key: what the host calls it by.
    pub key: String,
    /// The tooltip title, else the title.
    pub name: String,
    /// The icon name, or empty.
    pub icon: String,
    /// The icon's pixels (RGBA, straight alpha) when the item sends them instead of a name.
    pub pixmap: Option<(u32, u32, Rc<Vec<u8>>)>,
    pub has_menu: bool,
    /// Left click opens the menu (`ItemIsMenu`).
    pub only_menu: bool,
    /// The item is a Tailscale one with no usable icon: the built-in glyph is drawn.
    pub fallback_glyph: bool,
}

/// The recording indicator's state, from the capture surface (`RecordingIndicator`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Capture {
    /// `idle`, `countdown`, `starting`, `recording`, `finalizing`.
    pub state: String,
    pub countdown: u32,
    /// `m:ss`.
    pub elapsed: String,
    /// A recording a stop at the hovered time can trim.
    pub clean_stop: bool,
}

impl Capture {
    /// `capture.busy`: anything but idle.
    pub fn busy(&self) -> bool {
        !self.state.is_empty() && self.state != "idle"
    }

    pub fn recording(&self) -> bool {
        self.state == "recording"
    }
}

/// Which popup of the bar is open, for the selected look of its control.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Panel {
    Calendar,
    Metrics,
    Keyboard,
    Overflow,
    Notifications,
    Controls,
    Tray(usize),
}

/// A menu the bar has been asked to open, and the control it hangs from.
#[derive(Clone, Debug, PartialEq)]
pub struct BarMenu {
    /// The control's box in the bar's coordinates.
    pub anchor: AnchorRect,
    /// The popup whose selected look the control takes while the menu is up.
    pub panel: Panel,
    pub kind: crate::ui::menus::MenuKind,
}

/// The menu of the bar that is up, if any. The serial changes with every request, so the same menu asked for twice opens twice.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BarMenus {
    pub serial: u64,
    pub open: Option<BarMenu>,
}

/// The tooltip on show: what it says, and whether the bubble is up or fading out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TipView {
    pub tip: Tip,
    pub shown: bool,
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

/// Every state the bar and its popups read.
#[derive(Clone, Copy)]
pub struct Model {
    pub metrics_view: State<crate::ui::metrics::View>,
    pub services: State<ServicesView>,
    /// What the last process action said (the line under the Processes table).
    pub process_note: State<String>,
    pub calendar: State<crate::calendar_state::View>,
    pub tip: State<TipView>,
    pub clock: State<Clock>,
    pub indicators: State<Indicators>,
    pub privacy: State<Privacy>,
    pub metrics: State<Metrics>,
    pub keyboard: State<Keyboard>,
    /// The tray or keyboard menu the bar is to open or close.
    pub menus: State<BarMenus>,
    pub tray: State<Vec<TrayItem>>,
    pub capture: State<Capture>,
    /// The unread count of the bell, and a number that changes whenever a toast was archived.
    pub notifications: State<(i64, u64)>,
    /// The popups that are open.
    pub open: State<Vec<Panel>>,
    /// The monitors the metrics pill shows.
    pub monitors: State<Vec<Monitor>>,
    /// The bar is on its way in: the offset of the slide, 32 to 0 (`enterOffset`), ignored under reduced motion.
    pub entered: State<bool>,
    /// The installed applications, for the icon and name a process shows.
    pub applications: State<crate::applications::Applications>,
}

impl Model {
    /// The states, made on the plugin's thread.
    pub fn new(config: &Config) -> Self {
        Self {
            calendar: State::create_global(crate::calendar_state::View::opened(
                0,
                crate::calendar_state::Source::default(),
            )),
            metrics_view: State::create_global(crate::ui::metrics::View::default()),
            services: State::create_global(ServicesView::default()),
            process_note: State::create_global(String::new()),
            tip: State::create_global(TipView::default()),
            clock: State::create_global(Clock::default()),
            indicators: State::create_global(Indicators::default()),
            privacy: State::create_global(Privacy::default()),
            metrics: State::create_global(Metrics::default()),
            keyboard: State::create_global(Keyboard::default()),
            menus: State::create_global(BarMenus::default()),
            tray: State::create_global(Vec::new()),
            capture: State::create_global(Capture::default()),
            notifications: State::create_global((0, 0)),
            open: State::create_global(Vec::new()),
            monitors: State::create_global(config.monitors.clone()),
            entered: State::create_global(config.continuing),
            applications: State::create_global(crate::applications::Applications::default()),
        }
    }
}

/// The model, and the way to wake the shell after a write: what every data source holds.
#[derive(Clone)]
pub struct Hub {
    pub model: Model,
    waker: Rc<RefCell<Option<Waker>>>,
}

impl Hub {
    pub fn new(model: Model) -> Self {
        Self {
            model,
            waker: Rc::new(RefCell::new(None)),
        }
    }

    /// Gives the hub the shell's waker, once the shell exists.
    pub fn attach(&self, waker: Waker) {
        *self.waker.borrow_mut() = Some(waker);
    }

    /// Asks the shell for a turn: the roots read what was written.
    pub fn wake(&self) {
        if let Some(waker) = self.waker.borrow().as_ref() {
            waker.wake();
        }
    }
}
