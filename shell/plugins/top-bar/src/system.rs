//! The bar's system indicators that need a system service: network, Bluetooth, VPN, do not disturb, night light and power mode.
//!
//! `bingux-system` reads are blocking calls to a daemon or a program, so they run on one worker thread and reach the plugin
//! thread through a queue the plugin drains on a short timer. The network is read the way the QML does it: `nmcli` every five
//! seconds under a two second timeout, and an answer that is not a success is "unknown", which shows no icon.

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

use crate::model::{Extra, Link};

/// How often the services that cannot tell us of a change are read again.
pub const POLL: Duration = Duration::from_secs(5);
/// How often Bluetooth is read when nothing told us of a change.
const BLUETOOTH_REFRESH: Duration = Duration::from_secs(30);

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

fn work(sender: &Outbox<Update>, controls: &Controls) {
    let bluetooth = Bluetooth::system().ok();
    let bluetooth_watch = bluetooth.as_ref().and_then(|b| b.watch().ok());
    let power = Power::system().ok();
    let power_watch = power.as_ref().and_then(|p| p.watch().ok());
    let displays = Displays::session().ok();
    let vpns = controls
        .vpn
        .then(|| Vpns::new(NetworkManager::system().ok()));
    let mut bluetooth_due = Instant::now();
    let mut last = Instant::now() - POLL;
    loop {
        let now = Instant::now();
        let send = |update: Update| sender.send(update).is_ok();
        if bluetooth.is_some() || bluetooth_watch.is_some() {
            let changed = bluetooth_watch.as_ref().is_some_and(|w| w.changed());
            if changed || now >= bluetooth_due {
                bluetooth_due = now + BLUETOOTH_REFRESH;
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
        }
        let power_changed = power_watch.as_ref().is_some_and(|w| w.changed());
        if now.duration_since(last) >= POLL || power_changed {
            last = now;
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
            if controls.power {
                let profile = power
                    .as_ref()
                    .and_then(|p| p.profiles().ok())
                    .map(|profiles| profiles.active);
                if !send(Update::Power(profile)) {
                    return;
                }
            }
        }
        std::thread::sleep(Duration::from_secs(1));
    }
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
