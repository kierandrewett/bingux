//! What the bar shows, as state the roots read.
//!
//! Every value the QML bar took from a service, a helper or another process is a plain struct here, held in a global
//! [`State`] of the plugin's thread. The bar and its popups are separate roots in one process, so they share these states: a
//! write from a data source, a timer or an event repaints every root that read it. [`Hub`] is the one place that writes them and
//! wakes the shell; the sources never touch a root.

use std::ops::Deref;
use std::rc::Rc;

use bingux_shell_host::LateWaker;
use bingux_ui::desktop::AnchorRect;
use bingux_ui::embed::view::{State, WritableUtils};

use crate::config::Config;
use crate::ui::menus::MenuKind;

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

impl Privacy {
    /// What `top-bar::privacy` answers: whether the service answers, whether a microphone or a camera is in use, and the
    /// applications that record from a microphone.
    pub fn status(&self) -> serde_json::Value {
        serde_json::json!({
            "available": self.available,
            "microphoneCaptures": self.microphone,
            "cameraInUse": self.camera,
            "microphoneApps": self
                .microphone_apps
                .iter()
                .map(|app| serde_json::json!({ "name": app.name, "detail": app.detail }))
                .collect::<Vec<_>>(),
        })
    }
}

/// The keyboard layouts and the one in use.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Keyboard {
    /// The compositor has a list of sources to tell (it may be empty): the selector is drawn at all, with `--` for no layout.
    pub available: bool,
    pub sources: Vec<bingux_statusd_client::input::Source>,
    pub current: Option<usize>,
    /// A selection is under way: the selector takes no input.
    pub busy: bool,
    /// "Could not change keyboard layout", after a failed selection.
    pub error: bool,
    /// The row Super+Space reached, lit in the menu until a layout is chosen another way (`selectedIndex` of the QML while the
    /// selection is explicit); `None` lights the layout in use.
    pub selected: Option<usize>,
    /// The menu was opened by Super+Space and stays up until Super is let go; it takes no keyboard (`cycling`).
    pub cycling: bool,
}

impl Keyboard {
    /// The JSON of `top-bar::keyboard`: `desktopStateAvailable`, `inputSources` (type, id, shortName, displayName) and
    /// `currentInputSource` (one of them, or null). `bingux_statusd_client::input::layouts_of` reads it, as the lock screen
    /// does: that program is not a plugin and reaches the seat only through this export. An index the list lacks is no
    /// layout in use.
    pub fn answer(&self) -> serde_json::Value {
        let one = |source: &bingux_statusd_client::input::Source| {
            serde_json::json!({
                "type": source.kind,
                "id": source.id,
                "shortName": source.short_name,
                "displayName": source.display_name,
            })
        };
        serde_json::json!({
            "desktopStateAvailable": self.available,
            "inputSources": self.sources.iter().map(one).collect::<Vec<_>>(),
            "currentInputSource": self.current.and_then(|index| self.sources.get(index)).map(one),
        })
    }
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

/// Where the pointer came onto the indicator while a recording could be trimmed (`RecordingIndicator.hoveredAt`, `hoveredTime`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StopHover {
    /// When, in milliseconds since the epoch: what a stop cuts the recording at.
    pub at_ms: i64,
    /// The recording's elapsed time then, as the indicator writes it (`m:ss`).
    pub time: String,
}

/// The recording indicator's state, from the capture surface (`RecordingIndicator`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Capture {
    /// `idle`, `countdown`, `starting`, `recording`, `finalizing`.
    pub state: String,
    pub countdown: u32,
    /// `m:ss`.
    pub elapsed: String,
    /// A recording a stop at the hovered time can trim (`capture.cleanStop`).
    pub clean_stop: bool,
    /// Set while the pointer is on the indicator of a recording that can be trimmed.
    pub hover: Option<StopHover>,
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
    Workspaces,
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

/// Every state the bar and its popups read: the bar's own, and the monitor's and the calendar's it shares with the sidebar.
#[derive(Clone, Copy)]
pub struct Model {
    /// What the metrics and calendar popups read (the shared panes' states), reachable as fields of the model.
    pub panes: bingux_shell_panes::model::Model,
    pub clock: State<Clock>,
    pub indicators: State<Indicators>,
    pub privacy: State<Privacy>,
    pub keyboard: State<Keyboard>,
    /// The tray or keyboard menu the bar is to open or close.
    pub menus: State<BarMenus>,
    pub tray: State<Vec<TrayItem>>,
    pub capture: State<Capture>,
    /// The unread count of the bell, and a number that changes whenever a toast was archived.
    pub notifications: State<(i64, u64)>,
    /// The popups that are open.
    pub open: State<Vec<Panel>>,
    /// The workspaces, for the workspace button.
    pub workspaces: State<Vec<WorkspaceRow>>,
    /// What stands in each zone, which a change of `bingux.toml` or `top-bar.ini` replaces while the bar runs.
    pub arrangement: State<crate::layout::Arrangement>,
    /// The bar is on its way in: the offset of the slide, 32 to 0 (`enterOffset`), ignored under reduced motion.
    pub entered: State<bool>,
}

impl Deref for Model {
    type Target = bingux_shell_panes::model::Model;

    fn deref(&self) -> &Self::Target {
        &self.panes
    }
}

impl Model {
    /// The states, made on the plugin's thread.
    pub fn new(config: &Config) -> Self {
        Self {
            panes: bingux_shell_panes::model::Model::new(config.monitors.clone()),
            clock: State::create_global(Clock::default()),
            indicators: State::create_global(Indicators::default()),
            privacy: State::create_global(Privacy::default()),
            keyboard: State::create_global(Keyboard::default()),
            menus: State::create_global(BarMenus::default()),
            tray: State::create_global(Vec::new()),
            capture: State::create_global(Capture::default()),
            notifications: State::create_global((0, 0)),
            open: State::create_global(Vec::new()),
            workspaces: State::create_global(Vec::new()),
            arrangement: State::create_global(config.arrangement.clone()),
            entered: State::create_global(config.continuing),
        }
    }
}

/// A workspace as the workspace button lists it (`WorkspaceState.workspaces`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceRow {
    /// The compositor's id, which switching asks for.
    pub id: String,
    /// Its place in the list, counted from 1.
    pub number: u32,
    pub name: String,
    /// It is the one an output shows.
    pub active: bool,
}

impl WorkspaceRow {
    /// What the list names it: "2  Mail" (`WorkspaceWidget.qml:99`).
    pub fn row_label(&self) -> String {
        format!("{}  {}", self.number, self.name)
    }
}

/// What the workspace button says (`buttonLabel`, `WorkspaceWidget.qml:42`): the active workspace's number and name, or why none.
pub fn workspace_label(rows: &[WorkspaceRow]) -> String {
    match rows.iter().find(|row| row.active) {
        Some(row) => format!("{} \u{b7} {}", row.number, row.name),
        None if rows.is_empty() => "No workspaces".to_owned(),
        None => "Workspaces unavailable".to_owned(),
    }
}

/// The model, and the way to wake the shell after a write: what every data source holds.
#[derive(Clone)]
pub struct Hub {
    pub model: Model,
    /// The panes' hub: it holds the waker.
    pub panes: bingux_shell_panes::model::Hub,
}

impl Hub {
    pub fn new(model: Model, wake: LateWaker) -> Self {
        Self {
            model,
            panes: bingux_shell_panes::model::Hub::new(model.panes, wake),
        }
    }

    /// Asks the shell for a turn: the roots read what was written.
    pub fn wake(&self) {
        self.panes.wake();
    }

    /// Writes the keyboard state. The layouts' menu lists the layouts as they are now (`InputSourceSelector.qml` binds its rows
    /// to them): when it is up and something it shows changed, it is asked for again from the new state, which keeps it where it
    /// is and moves its lit row; a change of `busy` alone shows nothing. A list that went empty closes it
    /// (`reconcileSelection`, `InputSourceSelector.qml:55-60`).
    pub fn set_keyboard(&self, next: Keyboard) {
        let mut state = self.model.keyboard;
        let before = state.peek().clone();
        if before == next {
            return;
        }
        state.set(next.clone());
        let mut menus = self.model.menus;
        let mut now = menus.peek().clone();
        let changed = if let Some(BarMenu {
            kind: MenuKind::Keyboard(shown),
            ..
        }) = now.open.as_mut()
        {
            let seen = Keyboard {
                busy: before.busy,
                ..next.clone()
            };
            *shown = next.clone();
            seen != before
        } else {
            false
        };
        if next.sources.is_empty() && changed {
            now.open = None;
        }
        if changed {
            now.serial += 1;
        }
        if changed || now.open != menus.peek().open {
            menus.set(now);
        }
        self.wake();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(number: u32, name: &str, active: bool) -> WorkspaceRow {
        WorkspaceRow {
            id: name.to_lowercase(),
            number,
            name: name.to_owned(),
            active,
        }
    }

    #[test]
    fn the_workspace_button_says_the_active_ones_number_and_name_or_why_none() {
        let rows = [row(1, "Code", false), row(2, "Web", true)];
        assert_eq!(workspace_label(&rows), "2 \u{b7} Web");
        assert_eq!(rows[0].row_label(), "1  Code");
        assert_eq!(workspace_label(&[]), "No workspaces");
        assert_eq!(
            workspace_label(&[row(1, "Code", false)]),
            "Workspaces unavailable"
        );
    }

    #[test]
    fn the_privacy_status_names_the_devices_in_use_and_who_records() {
        assert_eq!(
            Privacy::default().status(),
            serde_json::json!({
                "available": false,
                "microphoneCaptures": false,
                "cameraInUse": false,
                "microphoneApps": [],
            })
        );
        let busy = Privacy {
            available: true,
            microphone: true,
            camera: false,
            microphone_apps: vec![CaptureApp {
                name: "Recorder".to_owned(),
                icon: "audio-input-microphone".to_owned(),
                detail: "Built-in microphone".to_owned(),
            }],
        };
        let status = busy.status();
        assert_eq!(status["available"], true);
        assert_eq!(status["microphoneCaptures"], true);
        assert_eq!(status["cameraInUse"], false);
        assert_eq!(
            status["microphoneApps"],
            serde_json::json!([{ "name": "Recorder", "detail": "Built-in microphone" }])
        );
    }

    fn layout(id: &str, short: &str, name: &str) -> bingux_statusd_client::input::Source {
        bingux_statusd_client::input::Source {
            kind: "xkb".to_owned(),
            id: id.to_owned(),
            short_name: short.to_owned(),
            display_name: name.to_owned(),
        }
    }

    #[test]
    fn the_keyboard_answer_is_what_the_lock_screens_reader_takes_back() {
        use bingux_statusd_client::input::{Layouts, layouts_of};
        let keyboard = Keyboard {
            available: true,
            sources: vec![
                layout("gb", "GB", "English (UK)"),
                layout("de", "DE", "German"),
            ],
            current: Some(1),
            ..Keyboard::default()
        };
        let answer = keyboard.answer();
        assert_eq!(answer["desktopStateAvailable"], true);
        assert_eq!(answer["inputSources"][0]["displayName"], "English (UK)");
        assert_eq!(answer["currentInputSource"]["id"], "de");
        assert_eq!(
            layouts_of(&answer),
            Some(Some(Layouts {
                sources: keyboard.sources.clone(),
                current: Some(1),
            }))
        );
    }

    #[test]
    fn a_seat_that_tells_no_layouts_or_cannot_be_read_gives_the_reader_no_layout_in_use() {
        use bingux_statusd_client::input::{Layouts, layouts_of};
        let empty = Keyboard {
            available: true,
            ..Keyboard::default()
        };
        assert_eq!(
            empty.answer()["currentInputSource"],
            serde_json::Value::Null
        );
        assert_eq!(
            layouts_of(&empty.answer()),
            Some(Some(Layouts::default())),
            "a seat that lists nothing is a list with no row"
        );
        assert_eq!(
            layouts_of(&Keyboard::default().answer()),
            Some(None),
            "a seat that cannot be read has no selector"
        );
    }
}
