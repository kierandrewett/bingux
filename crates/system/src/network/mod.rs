//! NetworkManager: radios, devices, Wi-Fi networks and profiles, VPN
//! profiles, and the actions that change them.
//!
//! [`NetworkManager::overview`] and [`NetworkManager::wifi`] are the state
//! snapshots, [`NetworkManager::watch`] says when to read them again. The
//! shapes and strings are those the `nmcli` views gave Settings, so its pages
//! keep working unchanged.
//!
//! Joining, bringing profiles up and taking them down wait for the result and
//! report failures in `nmcli`'s words (`Connection activation failed: (7)
//! Secrets were required, but not provided.`), which callers match on.

mod activate;
mod read;
mod types;
mod write;

use std::path::PathBuf;

use crate::{Bus, Result, SignalRule, Watch};

pub use types::*;
pub use write::{CONNECT, DOWN, RFKILL_CLASS, RFKILL_DEVICE, airplane_blocked, set_airplane_mode};

pub(crate) const SERVICE: &str = "org.freedesktop.NetworkManager";
pub(crate) const ROOT: &str = "/org/freedesktop/NetworkManager";
pub(crate) const SETTINGS: &str = "/org/freedesktop/NetworkManager/Settings";

/// NetworkManager on a bus.
#[derive(Clone, Debug)]
pub struct NetworkManager {
    pub(crate) bus: Bus,
    pub(crate) rfkill_class: PathBuf,
    pub(crate) rfkill_device: PathBuf,
    pub(crate) net_class: PathBuf,
}

impl NetworkManager {
    /// NetworkManager on the system bus.
    pub fn system() -> Result<Self> {
        Ok(Self::new(Bus::system()?))
    }

    pub fn new(bus: Bus) -> Self {
        Self {
            bus,
            rfkill_class: "/sys/class/rfkill".into(),
            rfkill_device: "/dev/rfkill".into(),
            net_class: "/sys/class/net".into(),
        }
    }

    /// The same, reading the kernel's views from other places. For tests.
    pub fn with_kernel_paths(
        mut self,
        rfkill_class: impl Into<PathBuf>,
        rfkill_device: impl Into<PathBuf>,
        net_class: impl Into<PathBuf>,
    ) -> Self {
        self.rfkill_class = rfkill_class.into();
        self.rfkill_device = rfkill_device.into();
        self.net_class = net_class.into();
        self
    }

    /// Fires when anything NetworkManager owns changes.
    pub fn watch(&self) -> Result<Watch> {
        self.bus.watch(&[SignalRule::service(SERVICE, ROOT)])
    }

    /// The signals that say the state of the link changed, and nothing else: a change of NetworkManager's own state or its list of
    /// active connections, and a change of an active connection (a VPN that connects). [`NetworkManager::watch`] hears every
    /// access point's signal strength too, which changes about every few seconds while the radio scans; a caller that shows only
    /// whether and how the machine is connected needs no more than these.
    pub fn link_signals() -> Vec<SignalRule> {
        vec![
            SignalRule {
                sender: Some(SERVICE.into()),
                path: Some(ROOT.into()),
                ..SignalRule::default()
            },
            SignalRule::service(SERVICE, &format!("{ROOT}/ActiveConnection")),
        ]
    }
}
