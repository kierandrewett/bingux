//! What NetworkManager says about Wi-Fi, and the commands that change it:
//! the networks in range, the saved profiles, joining, forgetting, and the
//! secrets a saved profile holds. The reading and the commands are
//! `bingux_system::network`, shared with the shell; this module keeps the
//! words a person reads and the snapshot builds' fakes.

use crate::backends;
#[cfg(feature = "snapshot")]
use crate::pages::network::model;
use crate::system::CommandError;
use bingux_ui::prelude::tr;

pub use bingux_system::network::{
    HiddenSecurity, Network, Saved, Security, Wifi as Model, band_label, signal_level,
};

/// The words for how a network protects itself.
pub trait SecurityLabel {
    fn label(self) -> String;
}

impl SecurityLabel for Security {
    fn label(self) -> String {
        match self {
            Self::Open => tr!("network-wifi-open-label"),
            Self::Owe => "Enhanced Open".to_string(),
            Self::Wep => "WEP".to_string(),
            Self::Wpa => "WPA / WPA2".to_string(),
            Self::Wpa2 => "WPA2".to_string(),
            Self::Wpa3 => "WPA3".to_string(),
            Self::Wpa2Wpa3 => "WPA2 / WPA3".to_string(),
            Self::Enterprise => "Enterprise (802.1X)".to_string(),
        }
    }
}

/// Words for a signal percentage, for the network screen.
pub fn signal_words(signal: u8) -> String {
    match signal {
        80..=u8::MAX => tr!("network-wifi-signal-excellent"),
        60..=79 => tr!("network-wifi-signal-good"),
        40..=59 => tr!("network-wifi-signal-fair"),
        _ => tr!("network-wifi-signal-weak"),
    }
}

/// Snapshot builds can stand in a Wi-Fi radio that is on, with one joined
/// network, two saved and others in range: `BINGUX_SETTINGS_FAKE_WIFI=1`, or
/// any `BINGUX_SETTINGS_FAKE_NETWORK` scenario (see `model::fake_scenario`).
/// `BINGUX_SETTINGS_FAKE_HOTSPOT=1` also runs a hotspot. Nothing is read from
/// `nmcli`, and no radio is changed.
#[cfg(feature = "snapshot")]
pub fn fake() -> Option<Model> {
    let scenario = model::fake_scenario();
    if scenario.is_none() && std::env::var_os("BINGUX_SETTINGS_FAKE_WIFI").is_none() {
        return None;
    }
    let scenario = scenario.unwrap_or_else(|| "online".to_string());
    let radio_on = !matches!(scenario.as_str(), "wifi-off" | "airplane" | "no-wifi");
    let joined = radio_on && scenario != "offline";
    let network = |ssid: &str, signal: u8, security: Security, in_use: bool, saved: bool| Network {
        ssid: bingux_ui::stress::data(ssid),
        signal,
        security,
        in_use,
        saved,
        band: if signal > 50 { "5 GHz" } else { "2.4 GHz" }.into(),
        rate: if signal > 50 {
            "540 Mbit/s"
        } else {
            "144 Mbit/s"
        }
        .into(),
        bssid: format!("A4:2B:B0:11:22:{signal:02X}"),
    };
    let profile = |name: &str, key_mgmt: &str, priority: i32, active: bool| Saved {
        name: bingux_ui::stress::data(name),
        uuid: format!("fake-wifi-{name}"),
        ssid: bingux_ui::stress::data(name),
        autoconnect: true,
        priority,
        ap: false,
        active,
        key_mgmt: key_mgmt.into(),
        metered: "unknown".into(),
        band: String::new(),
    };
    let mut saved = Vec::new();
    let mut networks = Vec::new();
    if scenario != "no-wifi" {
        saved.push(profile("Home", "wpa-psk", 0, joined));
        saved.push(profile("Office", "wpa-psk", 5, false));
        saved.push(profile("Old flat", "wpa-psk", 0, false));
        if std::env::var_os("BINGUX_SETTINGS_FAKE_HOTSPOT").is_some() {
            saved.push(Saved {
                ap: true,
                ..profile("Hotspot", "wpa-psk", 0, true)
            });
        }
    }
    if radio_on {
        networks = vec![
            network("Home", 82, Security::Wpa2, joined, true),
            network("Office", 64, Security::Wpa2Wpa3, false, true),
            network("Neighbour", 41, Security::Wpa3, false, false),
            network("Cafe Guest", 55, Security::Open, false, false),
            network("Campus", 36, Security::Enterprise, false, false),
        ];
    }
    Some(Model { networks, saved })
}

#[cfg(not(feature = "snapshot"))]
pub fn fake() -> Option<Model> {
    None
}

/// Whether snapshot fakes stand in for the system, so commands change nothing.
#[cfg(feature = "snapshot")]
pub fn faked() -> bool {
    fake().is_some()
}

#[cfg(not(feature = "snapshot"))]
pub fn faked() -> bool {
    false
}

/// Read the lists. Networks in range come from NetworkManager's cached scan
/// (a fresh scan can block for ten seconds); `rescan` and the poll loop refresh
/// it. With the radio off or blocked only the saved profiles are read.
pub fn load() -> Result<Model, CommandError> {
    if let Some(model) = fake() {
        return Ok(model);
    }
    backends::network()
        .and_then(|network| network.wifi())
        .map_err(backends::command_error)
}

/// Ask the radio for a fresh scan. A scan that cannot start (a busy radio)
/// is not an error: the list stays as it was.
pub fn rescan() {
    if !faked() {
        if let Ok(network) = backends::network() {
            network.rescan();
        }
    }
}

/// The sentence for a failed join: what probably went wrong and what to do.
/// What `nmcli` said goes to the log.
pub fn join_error(error: &CommandError) -> String {
    let said = error.0.trim();
    let lower = said.to_lowercase();
    if lower.contains("secrets were required") || lower.contains("(7)") {
        tr!("network-wifi-error-password-refused")
    } else if lower.contains("timeout expired") {
        tr!("network-wifi-error-timeout")
    } else if lower.contains("no network with ssid") || lower.contains("could not be found") {
        tr!("network-wifi-error-out-of-range")
    } else {
        super::super::plain(said, &tr!("network-wifi-error-join"))
    }
}

/// A password every fake join rejects, so a snapshot can show the failure.
#[cfg(feature = "snapshot")]
pub const FAKE_WRONG_PASSWORD: &str = "wrong-password";
/// Bring up a saved profile.
pub fn connect_saved(uuid: &str) -> Result<(), CommandError> {
    if faked() {
        return Ok(());
    }
    backends::network()
        .and_then(|network| network.connect_saved(uuid))
        .map_err(backends::command_error)
}

/// Join a network that is not saved yet; `password` is `None` for an open one.
pub fn connect_new(ssid: &str, password: Option<&str>) -> Result<(), CommandError> {
    #[cfg(feature = "snapshot")]
    if faked() {
        return fake_join(password == Some(FAKE_WRONG_PASSWORD));
    }
    backends::network()
        .and_then(|network| network.connect_new(ssid, password))
        .map_err(backends::command_error)
}

/// Join a hidden network. It cannot be scanned, so the profile is written
/// with the security the person chose, then brought up.
pub fn connect_hidden(
    ssid: &str,
    security: HiddenSecurity,
    password: &str,
) -> Result<(), CommandError> {
    #[cfg(feature = "snapshot")]
    if faked() {
        return fake_join(password == FAKE_WRONG_PASSWORD);
    }
    backends::network()
        .and_then(|network| network.connect_hidden(ssid, security, password))
        .map_err(backends::command_error)
}

/// Join an 802.1X network with a user name and password (PEAP with MSCHAPv2,
/// the method most schools and companies use), checking the server against
/// the system's certificate authorities.
pub fn connect_enterprise(ssid: &str, user: &str, password: &str) -> Result<(), CommandError> {
    #[cfg(feature = "snapshot")]
    if faked() {
        return fake_join(password == FAKE_WRONG_PASSWORD);
    }
    backends::network()
        .and_then(|network| network.connect_enterprise(ssid, user, password))
        .map_err(backends::command_error)
}

/// What a snapshot's fake join answers.
#[cfg(feature = "snapshot")]
fn fake_join(refused: bool) -> Result<(), CommandError> {
    if refused {
        Err(CommandError(
            "Connection activation failed: (7) Secrets were required, but not provided.".into(),
        ))
    } else {
        Ok(())
    }
}

/// Take a connection down.
pub fn disconnect(uuid: &str) -> Result<(), CommandError> {
    if faked() {
        return Ok(());
    }
    backends::network()
        .and_then(|network| network.disconnect(uuid))
        .map_err(backends::command_error)
}

/// Delete a saved profile, and with it the password.
pub fn forget(uuid: &str) -> Result<(), CommandError> {
    if faked() {
        return Ok(());
    }
    backends::network()
        .and_then(|network| network.forget(uuid))
        .map_err(backends::command_error)
}

/// The secret a saved profile holds: its WEP key or its WPA password, read
/// from NetworkManager. `Ok(None)` when the profile stores none (an open
/// network, or a secret kept by a keyring agent).
pub fn saved_secret(uuid: &str, key_mgmt: &str) -> Result<Option<String>, CommandError> {
    #[cfg(feature = "snapshot")]
    if uuid.starts_with("fake-wifi-") {
        return Ok(Some("correct horse battery staple".to_string()));
    }
    backends::network()
        .and_then(|network| network.saved_secret(uuid, key_mgmt))
        .map_err(backends::command_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signal_words_follow_the_bars() {
        assert_eq!(signal_words(65), "Good");
        assert_eq!(signal_words(90), "Excellent");
        assert_eq!(signal_words(45), "Fair");
        assert_eq!(signal_words(10), "Weak");
    }

    #[test]
    fn security_names_are_words() {
        assert_eq!(Security::Wpa2Wpa3.label(), "WPA2 / WPA3");
        assert_eq!(Security::Enterprise.label(), "Enterprise (802.1X)");
        assert_eq!(Security::Open.label(), "Open");
    }

    fn saved(name: &str, ssid: &str, active: bool) -> Saved {
        Saved {
            name: name.into(),
            uuid: format!("uuid-{name}"),
            ssid: ssid.into(),
            autoconnect: true,
            priority: 0,
            ap: false,
            active,
            key_mgmt: "wpa-psk".into(),
            metered: "unknown".into(),
            band: String::new(),
        }
    }

    #[test]
    fn a_network_screen_finds_its_profile_by_id_or_by_name() {
        let model = Model {
            networks: vec![Network {
                ssid: "Flat".into(),
                signal: 70,
                security: Security::Wpa2,
                in_use: true,
                saved: true,
                band: band_label(5180),
                rate: "300 Mbit/s".into(),
                bssid: "AA:AA".into(),
            }],
            saved: vec![
                saved("Flat 5G", "Flat", true),
                saved("Work", "Work", false),
                Saved {
                    ap: true,
                    ..saved("Hotspot", "Hotspot", true)
                },
            ],
        };
        let by_id = model.resolve("Flat 5G");
        assert_eq!(by_id.ssid, "Flat");
        assert!(by_id.network.is_some());
        let by_name = model.resolve("Flat");
        assert_eq!(by_name.profile.map(|p| p.name.as_str()), Some("Flat 5G"));
        let unknown = model.resolve("Stranger");
        assert!(unknown.profile.is_none() && unknown.network.is_none());
        assert_eq!(unknown.ssid, "Stranger");
        // A hotspot is not a network to join.
        assert!(model.resolve("Hotspot").profile.is_none());
        assert_eq!(model.hotspot().map(|h| h.name.as_str()), Some("Hotspot"));
        assert_eq!(model.joinable().count(), 2);
    }

    #[test]
    fn nmcli_errors_read_plainly() {
        let wrong = CommandError(
            "Connection activation failed: (7) Secrets were required, but not provided.".into(),
        );
        let text = join_error(&wrong);
        assert_eq!(
            text,
            "The password was not accepted. Check it and try again."
        );
        assert!(
            join_error(&CommandError("Timeout expired (90 seconds)".into()))
                .starts_with("The network did not answer in time.")
        );
        assert_eq!(
            join_error(&CommandError("Something else broke.".into())),
            "Could not join the network. Try again."
        );
    }
}
