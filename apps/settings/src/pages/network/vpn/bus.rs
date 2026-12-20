//! NetworkManager's connection settings over D-Bus.
//!
//! `nmcli` 1.54 cannot read or write a WireGuard profile's peers: its
//! `wireguard` setting lists no `peers` property, and `+wireguard.peer` is
//! read as the prefix of `wireguard.peer-routes`. NetworkManager itself has
//! them, as the `peers` property of the `wireguard` setting, reachable with
//! `Settings.Connection.GetSettings`, `GetSecrets` and `Update`.
//!
//! The calls are `bingux_system::vpn::ConnectionSettings`, which exchanges
//! settings as JSON shaped as `busctl --json=short` prints D-Bus values, so a
//! dictionary read here is written back with only the peers changed. This
//! module turns its failures into what a person reads.

use bingux_ui::prelude::tr;
use serde_json::Value;

use crate::backends;

/// What the person reads when the VPN settings cannot be understood.
fn unreadable() -> String {
    tr!("network-vpn-unreadable")
}

/// A backend failure as a sentence. The service's own words go to the log.
fn plain(error: bingux_system::Error) -> String {
    use bingux_system::ErrorKind;
    eprintln!(
        "bingux-settings: NetworkManager settings failed: {}",
        error.message
    );
    match error.kind {
        ErrorKind::Unavailable => tr!("network-vpn-peers-missing"),
        ErrorKind::NotFound => tr!("network-vpn-connection-not-found"),
        ErrorKind::Invalid => tr!("network-vpn-connection-unreadable"),
        _ => unreadable(),
    }
}

/// The D-Bus object path of the connection with this UUID.
pub fn connection_path(uuid: &str) -> Result<String, String> {
    backends::connection_settings()
        .and_then(|settings| settings.connection_path(uuid))
        .map_err(plain)
}

/// All settings of the connection at `path`, without secrets.
pub fn get_settings(path: &str) -> Result<Value, String> {
    backends::connection_settings()
        .and_then(|settings| settings.get_settings(path))
        .map_err(plain)
}

/// The secrets of one setting (`wireguard`) of the connection at `path`.
pub fn get_secrets(path: &str, setting: &str) -> Result<Value, String> {
    backends::connection_settings()
        .and_then(|settings| settings.get_secrets(path, setting))
        .map_err(plain)
}

/// Replace the connection at `path` with `settings` and save it. Secrets
/// that `settings` leaves out are kept by NetworkManager.
pub fn update(path: &str, settings: &Value) -> Result<(), String> {
    backends::connection_settings()
        .and_then(|connection| connection.update(path, settings))
        .map_err(plain)
}
