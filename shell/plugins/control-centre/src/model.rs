//! What the Control Centre shows, as state the roots read.
//!
//! Every value the QML took from a service, a worker or a preference is a plain struct here, held in one global [`State`] of
//! the plugin's thread. The card is one root, and the sources (Gnoblin's services, the system worker, the preferences) write
//! through [`Hub`], which wakes the shell so the root reads what was written.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

use bingux_shell_host::Waker;
use bingux_ui::embed::view::{State, WritableUtils};

/// The level and the mute of one sound device (`AudioLevel.qml`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Level {
    /// There is a default device and it is ready: otherwise the readout is a dash and the slider is off.
    pub ready: bool,
    pub muted: bool,
    /// 0 to 1.5 on the output, 0 to 1 on the microphone.
    pub volume: f64,
}

/// A sound device in a list.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: u64,
    pub title: String,
    pub default: bool,
}

/// The laptop battery (`SystemIndicators.qml:232-254`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Battery {
    pub present: bool,
    pub percentage: f64,
    pub charging: bool,
    pub full: bool,
}

impl Battery {
    /// `battery-level-N[-charging]-symbolic`, N the charge rounded to ten, and the charged glyph when full.
    pub fn icon(&self) -> String {
        if self.full {
            return "battery-level-100-charged-symbolic".to_owned();
        }
        let level = ((self.percentage / 10.0).round() as i64).clamp(0, 10) * 10;
        if self.charging {
            format!("battery-level-{level}-charging-symbolic")
        } else {
            format!("battery-level-{level}-symbolic")
        }
    }

    /// The accessible name.
    pub fn label(&self) -> String {
        format!("{}%", self.percentage.round() as i64)
    }
}

/// The link the network tile stands for (`SystemIndicators.updateNetworkState`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Link {
    #[default]
    Unknown,
    Offline,
    Wifi,
    Wired,
    Vpn,
    Other,
}

impl Link {
    pub fn icon(self) -> &'static str {
        match self {
            Self::Wifi => "network-wireless-signal-excellent-symbolic",
            Self::Wired => "network-wired-symbolic",
            Self::Vpn => "network-vpn-symbolic",
            Self::Other => "network-transmit-receive-symbolic",
            Self::Unknown | Self::Offline => "network-offline-symbolic",
        }
    }

    /// The tile's title: "Ethernet", "VPN" or "Wi-Fi".
    pub fn title(self) -> &'static str {
        match self {
            Self::Wired => "Ethernet",
            Self::Vpn => "VPN",
            _ => "Wi-Fi",
        }
    }

    /// The tile's subtitle: "Not connected", "Unavailable" or "Connected".
    pub fn subtitle(self) -> &'static str {
        match self {
            Self::Offline => "Not connected",
            Self::Unknown => "Unavailable",
            _ => "Connected",
        }
    }

    pub fn connected(self) -> bool {
        !matches!(self, Self::Unknown | Self::Offline)
    }
}

/// A saved connection (`nmcli connection show` row).
#[derive(Clone, Debug, PartialEq)]
pub struct Connection {
    pub uuid: String,
    pub kind: String,
    pub name: String,
    pub connected: bool,
}

/// A Wi-Fi network in range.
#[derive(Clone, Debug, PartialEq)]
pub struct Wifi {
    pub name: String,
    pub connected: bool,
    pub signal: u8,
    pub security: String,
}

/// The Wi-Fi radio, kept apart from the connections (`wifiRadioState`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Radio {
    #[default]
    Unknown,
    Enabled,
    Disabled,
}

/// The network page's data.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Net {
    pub connections: Vec<Connection>,
    pub wifi: Vec<Wifi>,
    pub radio: Radio,
    /// The radio is being read or switched.
    pub radio_busy: bool,
    pub loading_connections: bool,
    pub scanning: bool,
    /// A connection change in flight: its uuid and whether it goes up.
    pub pending: Option<(String, bool)>,
    pub error: String,
}

/// A Bluetooth device.
#[derive(Clone, Debug, PartialEq)]
pub struct BtDevice {
    pub mac: String,
    pub name: String,
    pub icon: String,
    pub paired: bool,
    pub connected: bool,
    /// `Connecting…` or `Disconnecting…` while a change is in flight.
    pub busy: Option<bool>,
}

/// Bluetooth.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bluetooth {
    pub adapter: bool,
    pub powered: bool,
    pub discovering: bool,
    pub devices: Vec<BtDevice>,
}

/// A VPN row (`ControlCentreServices` `vpns`).
#[derive(Clone, Debug, PartialEq)]
pub struct Vpn {
    pub id: String,
    pub name: String,
    pub subtitle: String,
    pub connected: bool,
    pub can_toggle: bool,
    /// Tailscale: this machine and its peers; every other row has none.
    pub nodes: Vec<Node>,
    /// Tailscale: the id of the exit node in use, empty for none.
    pub exit_node: String,
    /// Tailscale: the flags it reports (`accept-dns`, `accept-routes`, `shields-up`, `exit-node-allow-lan-access`).
    pub preferences: BTreeMap<String, bool>,
}

impl Vpn {
    /// A row with no Tailscale data.
    pub fn plain(id: &str, name: &str, subtitle: &str, connected: bool, can_toggle: bool) -> Self {
        Self {
            id: id.to_owned(),
            name: name.to_owned(),
            subtitle: subtitle.to_owned(),
            connected,
            can_toggle,
            nodes: Vec::new(),
            exit_node: String::new(),
            preferences: BTreeMap::new(),
        }
    }
}

/// A machine of a Tailscale network, or a location of an exit node provider (`TailscalePage.qml` `nodes`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Node {
    pub id: String,
    pub name: String,
    pub dns: String,
    pub ips: Vec<String>,
    pub os: String,
    pub online: bool,
    /// This machine.
    pub is_self: bool,
    pub exit_option: bool,
    /// `Mullvad`, `VPN provider` or empty for a machine of the tailnet.
    pub provider: String,
    pub country: String,
    pub country_code: String,
    pub city: String,
}

/// The VPN page's public address details.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Public {
    #[default]
    Idle,
    Busy,
    Ready {
        ip: String,
        provider: String,
        country: String,
        region: String,
    },
    Error(String),
}

/// The power modes and the one in use.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PowerModes {
    pub available: bool,
    pub profile: String,
    pub profiles: Vec<String>,
}

/// Night light.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Night {
    pub available: bool,
    pub enabled: bool,
    pub active: bool,
}

/// What a media player offers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Player {
    pub id: String,
    pub identity: String,
    pub title: String,
    pub artist: String,
    pub art: Option<PathBuf>,
    pub playing: bool,
    pub position: f64,
    pub length: Option<f64>,
    pub can_play: bool,
    pub can_previous: bool,
    pub can_next: bool,
    pub can_seek: bool,
}

/// The optional tiles that show (`controlCentre` preference).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown {
    pub vpn: bool,
    pub dnd: bool,
    pub night_light: bool,
    pub power: bool,
    pub awake: bool,
}

impl Default for Shown {
    fn default() -> Self {
        Self {
            vpn: true,
            dnd: true,
            night_light: false,
            power: false,
            awake: false,
        }
    }
}

/// Everything the card shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Data {
    pub output: Level,
    pub input: Level,
    pub outputs: Vec<Device>,
    pub inputs: Vec<Device>,
    pub battery: Battery,
    pub link: Link,
    pub net: Net,
    pub bluetooth: Bluetooth,
    pub vpns: Vec<Vpn>,
    pub public: Public,
    pub dnd_available: bool,
    pub dnd: bool,
    pub night: Night,
    pub power: PowerModes,
    pub awake_available: bool,
    pub awake: bool,
    /// The worker answered at least once.
    pub ready: bool,
    /// A worker action is in flight.
    pub busy: bool,
    /// "Desktop controls are unavailable." and the like.
    pub error: String,
    pub shown: Shown,
    /// `desktop.controlOrder`.
    pub order: Vec<String>,
    /// `desktop.controlLayout`: which sections and header and volume members show, and in which order.
    pub groups: crate::layout::Groups,
    pub players: Vec<Player>,
    pub selected_player: Option<String>,
    pub account_image: Option<PathBuf>,
    /// The card is in a session before a login (`greeter`, `kiosk`) or over a locked one: only the controls `SessionServices.qml`
    /// grants show (volume and the microphone, Do Not Disturb, the network, the battery and Power options, and power mode).
    pub restricted: bool,
}

impl Data {
    /// The player the media card shows: the selected one, else the first playing, else the first (`mediaPlayer`).
    pub fn player(&self) -> Option<&Player> {
        self.selected_player
            .as_ref()
            .and_then(|id| self.players.iter().find(|player| &player.id == id))
            .or_else(|| self.players.iter().find(|player| player.playing))
            .or_else(|| self.players.first())
    }
}

/// A page behind the overview (`detailPage`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Network,
    Bluetooth,
    Audio,
    Display,
    Vpn,
    Power,
    Customise,
    Session,
}

impl Page {
    /// The name `controls page <name>` takes.
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "network" => Self::Network,
            "bluetooth" => Self::Bluetooth,
            "audio" => Self::Audio,
            "display" => Self::Display,
            "vpn" => Self::Vpn,
            "power" => Self::Power,
            "customise" => Self::Customise,
            "session" => Self::Session,
            _ => return None,
        })
    }
}

/// A session action (`SessionPower.qml`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionAction {
    Suspend,
    Logout,
    Reboot,
    Poweroff,
    /// Offered only in a session the session manager hosts (`switchUserAction`).
    SwitchUser,
}

impl SessionAction {
    /// The actions of a session that has no session manager, in order.
    pub const ALL: [Self; 4] = [Self::Suspend, Self::Logout, Self::Reboot, Self::Poweroff];
    /// The actions of a session the session manager hosts: the same, and Switch User last (`actions`).
    pub const HOSTED: [Self; 5] = [
        Self::Suspend,
        Self::Logout,
        Self::Reboot,
        Self::Poweroff,
        Self::SwitchUser,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Suspend => "Suspend",
            Self::Logout => "Log Out",
            Self::Reboot => "Restart",
            Self::Poweroff => "Shut Down",
            Self::SwitchUser => "Switch User",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Suspend => "weather-clear-night-symbolic",
            Self::Logout => "system-log-out-symbolic",
            Self::Reboot => "system-reboot-symbolic",
            Self::Poweroff => "system-shutdown-symbolic",
            Self::SwitchUser => "system-switch-user-symbolic",
        }
    }

    /// The method of the compositor's `gnoblin.session` that does it. Switch User has none: a session without the session manager
    /// does not offer it.
    pub fn method(self) -> Option<&'static str> {
        use gnoblin::tree::schema::gnoblin::session::function;
        Some(match self {
            Self::Suspend => function::SUSPEND,
            Self::Logout => function::LOGOUT,
            Self::Reboot => function::REBOOT,
            Self::Poweroff => function::POWEROFF,
            Self::SwitchUser => return None,
        })
    }

    /// What the session manager is asked.
    pub fn request(self) -> crate::bsm::Request {
        match self {
            Self::Suspend => crate::bsm::Request::Suspend,
            Self::Logout => crate::bsm::Request::Logout,
            Self::Reboot => crate::bsm::Request::Reboot,
            Self::Poweroff => crate::bsm::Request::Poweroff,
            Self::SwitchUser => crate::bsm::Request::SwitchUser,
        }
    }

    /// Whether the glyph and title are danger-coloured.
    pub fn destructive(self) -> bool {
        !matches!(self, Self::Suspend | Self::SwitchUser)
    }

    pub fn body(self) -> &'static str {
        match self {
            Self::Suspend | Self::SwitchUser => "Your session will remain open.",
            _ => "Save your work before continuing.",
        }
    }
}

/// Who carries out the page's actions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Manager {
    /// The card fades the screen itself and asks the compositor's `gnoblin.session`.
    #[default]
    Standalone,
    /// The session manager decides, authorises and animates; the card asks and follows its outcome (`BsmMode.integrated`).
    /// `phase` is the label of the open operation's phase, shown while a request is open.
    Hosted { phase: &'static str },
}

/// The power options page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Session {
    pub pending: Option<SessionAction>,
    pub busy: bool,
    pub error: String,
    pub manager: Manager,
}

/// Where the card is: which page, and the small states of the pages.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub page: Option<Page>,
    /// The sound page shows the microphone.
    pub input: bool,
    pub session: Session,
    /// The VPN page's connection details are open.
    pub details_open: bool,
    /// The Tailscale page is open over the VPN page (`tailscaleOpen`).
    pub tailscale: Option<crate::tailscale::State>,
}

/// The states the card reads.
#[derive(Clone, Copy)]
pub struct Model {
    pub data: State<Data>,
    pub view: State<View>,
}

impl Model {
    /// The states, made on the plugin's thread.
    pub fn new() -> Self {
        Self {
            data: State::create_global(Data::default()),
            view: State::create_global(View::default()),
        }
    }
}

impl Default for Model {
    fn default() -> Self {
        Self::new()
    }
}

/// The model and the way to wake the shell after a write: what every source holds.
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

    pub fn wake(&self) {
        if let Some(waker) = self.waker.borrow().as_ref() {
            waker.wake();
        }
    }

    /// Changes the data in place, and repaints only when something differs.
    pub fn data(&self, change: impl FnOnce(&mut Data)) {
        let mut state = self.model.data;
        let mut next = state.peek().clone();
        change(&mut next);
        if next != *state.peek() {
            state.set(next);
            self.wake();
        }
    }

    /// Changes the view in place.
    pub fn view(&self, change: impl FnOnce(&mut View)) {
        let mut state = self.model.view;
        let mut next = state.peek().clone();
        change(&mut next);
        if next != *state.peek() {
            state.set(next);
            self.wake();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_battery_icon_rounds_to_ten_and_marks_charging_and_full() {
        let mut battery = Battery {
            present: true,
            percentage: 84.0,
            ..Battery::default()
        };
        assert_eq!(battery.icon(), "battery-level-80-symbolic");
        battery.charging = true;
        assert_eq!(battery.icon(), "battery-level-80-charging-symbolic");
        battery.full = true;
        assert_eq!(battery.icon(), "battery-level-100-charged-symbolic");
        assert_eq!(battery.label(), "84%");
    }

    #[test]
    fn the_media_card_follows_the_selected_then_the_playing_player() {
        let mut data = Data::default();
        for (id, playing) in [("a", false), ("b", true)] {
            data.players.push(Player {
                id: id.into(),
                playing,
                ..Player::default()
            });
        }
        assert_eq!(data.player().map(|p| p.id.as_str()), Some("b"));
        data.selected_player = Some("a".into());
        assert_eq!(data.player().map(|p| p.id.as_str()), Some("a"));
        data.selected_player = Some("gone".into());
        assert_eq!(data.player().map(|p| p.id.as_str()), Some("b"));
    }

    #[test]
    fn page_names_are_the_ones_the_control_command_takes() {
        assert_eq!(Page::parse("audio"), Some(Page::Audio));
        assert_eq!(Page::parse("sound"), None);
    }
}
