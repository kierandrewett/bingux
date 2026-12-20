//! Handles to the system backends Settings shares with the shell
//! (`bingux-system`): one connection each, made on first use and kept.
//!
//! A connection that could not be made (the bus or the service is not there
//! yet) is tried again on the next call, so a page that opens before
//! NetworkManager is up recovers on its next poll.

use std::sync::Mutex;

use bingux_system as sys;

use crate::system::CommandError;

fn cached<T: Clone>(
    slot: &Mutex<Option<T>>,
    make: impl FnOnce() -> sys::Result<T>,
) -> sys::Result<T> {
    let mut slot = slot.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(handle) = slot.as_ref() {
        return Ok(handle.clone());
    }
    let handle = make()?;
    *slot = Some(handle.clone());
    Ok(handle)
}

static SYSTEM_BUS: Mutex<Option<sys::Bus>> = Mutex::new(None);
static SESSION_BUS: Mutex<Option<sys::Bus>> = Mutex::new(None);

/// The system bus, connected once.
pub fn system_bus() -> sys::Result<sys::Bus> {
    cached(&SYSTEM_BUS, sys::Bus::system)
}

/// The session bus, connected once.
pub fn session_bus() -> sys::Result<sys::Bus> {
    cached(&SESSION_BUS, sys::Bus::session)
}

pub fn network() -> sys::Result<sys::network::NetworkManager> {
    system_bus().map(sys::network::NetworkManager::new)
}

pub fn connection_settings() -> sys::Result<sys::vpn::ConnectionSettings> {
    system_bus().map(sys::vpn::ConnectionSettings::new)
}

pub fn bluetooth() -> sys::Result<sys::bluetooth::Bluetooth> {
    system_bus().map(sys::bluetooth::Bluetooth::new)
}

pub fn power() -> sys::Result<sys::power::Power> {
    system_bus().map(sys::power::Power::new)
}

pub fn displays() -> sys::Result<sys::display::Displays> {
    session_bus().map(sys::display::Displays::new)
}

/// A backend failure as the error type of Settings' command helpers. The
/// message keeps the service's words, which the pages match on.
pub fn command_error(error: sys::Error) -> CommandError {
    CommandError(error.message)
}

/// The GSettings keys of the system backends, read and written through the
/// same command runner as the rest of Settings, so a test or snapshot run
/// never touches the real settings.
pub struct SettingsRunner;

impl sys::display::Gsettings for SettingsRunner {
    fn get(&self, schema: &str, key: &str) -> sys::Result<String> {
        crate::system::gsettings_get(schema, key).map_err(|error| sys::Error::failed(error.0))
    }

    fn set(&self, schema: &str, key: &str, value: &str) -> sys::Result<()> {
        crate::system::gsettings_set(schema, key, value)
            .map(|_| ())
            .map_err(|error| sys::Error::failed(error.0))
    }
}
