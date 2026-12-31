//! The bar's system indicators that need a system service: network, Bluetooth, VPN, do not disturb, night light and power mode.
//!
//! `bingux-system` reads are blocking calls to a daemon or a program, so they run on one worker thread and reach the plugin
//! thread through a queue the plugin drains on a short timer. The worker sleeps until a service says it changed: one watch hears
//! BlueZ, UPower and power-profiles-daemon, NetworkManager's link state and dconf's writer, and only the service that spoke is read
//! again (the network the way the QML does it, with `nmcli` under a two second timeout, and an answer that is not a success is
//! "unknown", which shows no icon). A slow read, once a minute (half a minute for the settings), is for a service that came onto the
//! bus after the watch was made.

use std::process::{Command, Stdio};
use std::sync::mpsc::Receiver;

use bingux_shell_host::LateWaker;

use bingux_shell_panes::wire::{self, Outbox};
use std::time::{Duration, Instant};

use bingux_system::bluetooth::Bluetooth;
use bingux_system::display::{Displays, GsettingsCli, NightLight};
use bingux_system::network::NetworkManager;
use bingux_system::power::Power;
use bingux_system::vpn::Vpns;
use bingux_system::{Bus, SignalRule};

use crate::model::{Extra, Link};

/// How long the link (NetworkManager, through `nmcli`) and the power mode go without a read when no signal said they changed: the
/// signals are the way to hear of a change, and this is for a service that came onto the bus after the watch was made.
pub const POLL: Duration = Duration::from_secs(60);
/// How long Bluetooth goes without a read when nothing told us of a change.
const BLUETOOTH_REFRESH: Duration = Duration::from_secs(60);
/// How long do not disturb and the night light go without a read when dconf said nothing: a settings backend that is not dconf
/// (a keyfile) sends no signal.
const SETTINGS_REFRESH: Duration = Duration::from_secs(30);

/// A fresh reading of one service.
#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    Network(Link),
    /// The number of connected devices while the adapter is on; `None` when there is no adapter or it is off.
    Bluetooth(Option<usize>),
    /// The VPN rows: `(name, connected, subtitle)`.
    Vpn(Vec<(String, bool, String)>),
    DoNotDisturb(bool),
    NightLight(NightLightState),
    Power(Option<String>),
}

/// What the night light is doing (`SystemIndicators.qml`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NightLightState {
    pub available: bool,
    /// The setting is on: the colour shifts on its schedule.
    pub scheduled: bool,
    /// The colour is shifted now.
    pub active: bool,
}

/// The network state `nmcli -t -f DEVICE,TYPE,STATE device` describes (`updateNetworkState`).
pub fn link_of(output: &str) -> Link {
    let mut next = Link::Offline;
    for line in output.trim().lines() {
        let fields: Vec<&str> = line.split(':').collect();
        if fields.len() < 3 || !fields[2].starts_with("connected") {
            continue;
        }
        match fields[1] {
            "wifi" | "802-11-wireless" => {
                next = Link::Wifi;
                break;
            }
            "ethernet" => next = Link::Wired,
            "tun" if next == Link::Offline => next = Link::Vpn,
            _ if next == Link::Offline => next = Link::Other,
            _ => {}
        }
    }
    next
}

/// Reads the network as the bar always has.
fn read_network() -> Link {
    let output = Command::new("timeout")
        .args(["2s", "nmcli", "-t", "-f", "DEVICE,TYPE,STATE", "device"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    match output {
        Ok(output) if output.status.success() => link_of(&String::from_utf8_lossy(&output.stdout)),
        _ => Link::Unknown,
    }
}

/// The words after a VPN's name: where it goes, or how it stands.
fn subtitle(row: &bingux_system::vpn::Provider) -> String {
    if row.country.is_empty() {
        format!("{:?}", row.status)
    } else {
        row.country.clone()
    }
}

/// The label of the VPN indicator (`extraIndicators`).
pub fn vpn_extra(rows: &[(String, bool, String)]) -> Extra {
    let connected: Vec<String> = rows
        .iter()
        .filter(|(_, connected, _)| *connected)
        .map(|(name, _, subtitle)| format!("{name}, {subtitle}"))
        .collect();
    Extra {
        icon: "network-vpn-symbolic".to_owned(),
        active: !connected.is_empty(),
        label: format!(
            "VPN: {}",
            if connected.is_empty() {
                "Disconnected".to_owned()
            } else {
                connected.join("; ")
            }
        ),
    }
}

/// The do not disturb indicator.
pub fn dnd_extra(on: bool) -> Extra {
    Extra {
        icon: "notifications-disabled-symbolic".to_owned(),
        active: on,
        label: format!("Do Not Disturb: {}", if on { "On" } else { "Off" }),
    }
}

/// The night light indicator.
pub fn night_light_extra(state: NightLightState) -> Extra {
    let word = if !state.available {
        "Unavailable"
    } else if state.active {
        "On"
    } else if state.scheduled {
        "Scheduled"
    } else {
        "Off"
    };
    Extra {
        icon: "night-light-symbolic".to_owned(),
        active: state.active,
        label: format!("Night Light: {word}"),
    }
}

/// The power mode indicator: `profile` is what the daemon reports, `None` when there is no daemon.
pub fn power_extra(profile: Option<&str>) -> Extra {
    let name = profile
        .filter(|name| matches!(*name, "power-saver" | "balanced" | "performance"))
        .unwrap_or("balanced");
    let word = match (profile.is_some(), name) {
        (false, _) => "Unavailable",
        (true, "power-saver") => "Power Saver",
        (true, "performance") => "Performance",
        (true, _) => "Balanced",
    };
    Extra {
        icon: format!("power-profile-{name}-symbolic"),
        active: profile.is_some(),
        label: format!("Power mode: {word}"),
    }
}

/// Which optional indicators the bar has (`ControlCentreServices.showControl`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Controls {
    pub vpn: bool,
    pub dnd: bool,
    pub night_light: bool,
    pub power: bool,
}

impl Controls {
    /// The controls named by `names`.
    pub fn from_names(names: &[String]) -> Self {
        let has = |name: &str| names.iter().any(|n| n == name);
        Self {
            vpn: has("vpn"),
            dnd: has("dnd"),
            night_light: has("night-light"),
            power: has("power"),
        }
    }
}

/// The worker's queue, read on the plugin thread.
pub struct Feed {
    receiver: Receiver<Update>,
}

impl Feed {
    /// Every update that arrived since the last call.
    pub fn drain(&self) -> Vec<Update> {
        self.receiver.try_iter().collect()
    }
}

/// Starts the worker. It ends by itself when the [`Feed`] is dropped.
pub fn start(controls: Controls, wake: &LateWaker) -> Feed {
    let (sender, receiver) = wire::channel(wake);
    let spawned = std::thread::Builder::new()
        .name("top-bar-system".to_owned())
        .spawn(move || work(&sender, &controls));
    if spawned.is_err() {
        // No thread: the system indicators stay empty; the bar says nothing wrong.
    }
    Feed { receiver }
}

/// The groups of signals the worker hears, as the bits [`Watch::wait_groups`] answers with.
const BLUETOOTH_CHANGED: u64 = 1;
const POWER_CHANGED: u64 = 1 << 1;
const LINK_CHANGED: u64 = 1 << 2;
/// The desktop's settings (dconf) changed: do not disturb and the night light are read from them.
const SETTINGS_CHANGED: u64 = 1 << 3;

/// The settings daemon's own signal: dconf's writer says so after every write to the user's database.
fn settings_signals() -> Vec<SignalRule> {
    vec![SignalRule {
        interface: Some("ca.desrt.dconf.Writer".into()),
        member: Some("Notify".into()),
        ..SignalRule::default()
    }]
}

fn work(sender: &Outbox<Update>, controls: &Controls) {
    let bluetooth = Bluetooth::system().ok();
    let power = Power::system().ok();
    let displays = Displays::session().ok();
    let vpns = controls
        .vpn
        .then(|| Vpns::new(NetworkManager::system().ok()));
    // One watch for every service the worker follows, so one thread and one connection to each bus serve all of them. What a
    // service tells is what is read again: nothing is read on a timer for a service that can say it changed.
    let system = Bus::system().ok();
    let session = (controls.dnd || controls.night_light)
        .then(|| Bus::session().ok())
        .flatten();
    let mut groups = Vec::new();
    for (bit, bus, rules) in [
        (BLUETOOTH_CHANGED, &system, Bluetooth::signals()),
        (POWER_CHANGED, &system, Power::signals()),
        (LINK_CHANGED, &system, NetworkManager::link_signals()),
        (SETTINGS_CHANGED, &session, settings_signals()),
    ] {
        if let Some(bus) = bus {
            groups.push((bit, bus, rules));
        }
    }
    // The bit of a group is its place in the list, so a bus that is missing leaves no hole to mistake for another group.
    let watched: Vec<u64> = groups.iter().map(|(bit, _, _)| *bit).collect();
    let watch = bingux_system::watch_across(
        &groups
            .iter()
            .map(|(_, bus, rules)| (*bus, rules.clone()))
            .collect::<Vec<_>>(),
    )
    .ok();
    let heard = |mask: u64| {
        watched
            .iter()
            .enumerate()
            .filter(|(place, _)| mask & (1_u64 << *place) != 0)
            .fold(0_u64, |all, (_, bit)| all | *bit)
    };
    let now = Instant::now();
    let mut due = Due {
        bluetooth: now,
        link: now,
        settings: now,
        power: now,
    };
    let mut changed = BLUETOOTH_CHANGED | POWER_CHANGED | LINK_CHANGED | SETTINGS_CHANGED;
    loop {
        let now = Instant::now();
        let send = |update: Update| sender.send(update).is_ok();
        if bluetooth.is_some() && (changed & BLUETOOTH_CHANGED != 0 || now >= due.bluetooth) {
            due.bluetooth = now + BLUETOOTH_REFRESH;
            let count = bluetooth
                .as_ref()
                .and_then(|b| b.state().ok())
                .and_then(|state| {
                    state
                        .adapter
                        .filter(|adapter| adapter.powered)
                        .map(|_| state.devices.iter().filter(|d| d.connected).count())
                });
            if !send(Update::Bluetooth(count)) {
                return;
            }
        }
        if changed & LINK_CHANGED != 0 || now >= due.link {
            due.link = now + POLL;
            if !send(Update::Network(read_network())) {
                return;
            }
            if let Some(vpns) = &vpns {
                let rows = vpns
                    .rows()
                    .iter()
                    .map(|row| (row.name.clone(), row.connected, subtitle(row)))
                    .collect();
                if !send(Update::Vpn(rows)) {
                    return;
                }
            }
        }
        if changed & SETTINGS_CHANGED != 0 || now >= due.settings {
            due.settings = now + SETTINGS_REFRESH;
            if controls.dnd {
                let on = bingux_system::display::Gsettings::get(
                    &GsettingsCli,
                    "org.gnome.desktop.notifications",
                    "show-banners",
                )
                .map(|value| value.trim() == "false")
                .unwrap_or(false);
                if !send(Update::DoNotDisturb(on)) {
                    return;
                }
            }
            if controls.night_light {
                let settings = NightLight::new(&GsettingsCli).read();
                let state = NightLightState {
                    available: settings.is_ok(),
                    scheduled: settings.as_ref().is_ok_and(|night| night.enabled),
                    active: displays.as_ref().is_some_and(Displays::night_light_active),
                };
                if !send(Update::NightLight(state)) {
                    return;
                }
            }
        }
        if controls.power && (changed & POWER_CHANGED != 0 || now >= due.power) {
            due.power = now + POLL;
            let profile = power
                .as_ref()
                .and_then(|p| p.profiles().ok())
                .map(|profiles| profiles.active);
            if !send(Update::Power(profile)) {
                return;
            }
        }
        // Asleep until a service says it changed, or until the next read that no signal can ask for is due.
        let next = [
            bluetooth.is_some().then_some(due.bluetooth),
            Some(due.link),
            (controls.dnd || controls.night_light).then_some(due.settings),
            controls.power.then_some(due.power),
        ]
        .into_iter()
        .flatten()
        .min()
        .unwrap_or(now + POLL);
        let wait = next.saturating_duration_since(Instant::now());
        changed = match &watch {
            Some(watch) => heard(watch.wait_groups(wait)),
            None => {
                std::thread::sleep(wait);
                0
            }
        };
    }
}

/// When each service is next read though no signal asked for it.
struct Due {
    bluetooth: Instant,
    link: Instant,
    settings: Instant,
    power: Instant,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wireless_link_wins_over_everything() {
        let text = "lo:loopback:unmanaged\neth0:ethernet:connected\nwlan0:wifi:connected\n";
        assert_eq!(link_of(text), Link::Wifi);
    }

    #[test]
    fn wired_beats_a_tunnel_and_a_tunnel_beats_something_else() {
        assert_eq!(
            link_of("eth0:ethernet:connected\ntun0:tun:connected"),
            Link::Wired
        );
        assert_eq!(
            link_of("tun0:tun:connected\nbr0:bridge:connected"),
            Link::Vpn
        );
        assert_eq!(link_of("br0:bridge:connected"), Link::Other);
        assert_eq!(link_of("wlan0:wifi:connecting"), Link::Offline);
        assert_eq!(link_of(""), Link::Offline);
        assert_eq!(link_of("wlan0:wifi:connected (externally)"), Link::Wifi);
    }

    #[test]
    fn the_indicator_words_are_the_qml_s() {
        assert_eq!(dnd_extra(true).label, "Do Not Disturb: On");
        assert_eq!(
            night_light_extra(NightLightState {
                available: true,
                scheduled: true,
                active: false
            })
            .label,
            "Night Light: Scheduled"
        );
        assert_eq!(
            night_light_extra(NightLightState::default()).label,
            "Night Light: Unavailable"
        );
        assert_eq!(
            power_extra(Some("performance")).label,
            "Power mode: Performance"
        );
        assert_eq!(
            power_extra(Some("performance")).icon,
            "power-profile-performance-symbolic"
        );
        let none = power_extra(None);
        assert!(!none.active);
        assert_eq!(none.label, "Power mode: Unavailable");
        assert_eq!(none.icon, "power-profile-balanced-symbolic");
    }

    #[test]
    fn the_vpn_label_lists_the_connected_ones() {
        let rows = vec![
            ("Work".to_owned(), true, "Sweden".to_owned()),
            ("Home".to_owned(), false, "Disconnected".to_owned()),
        ];
        let extra = vpn_extra(&rows);
        assert!(extra.active);
        assert_eq!(extra.label, "VPN: Work, Sweden");
        assert_eq!(vpn_extra(&rows[1..]).label, "VPN: Disconnected");
    }
}
