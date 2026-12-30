//! BlueZ: the adapter's power and visibility, the devices it knows, pairing,
//! connecting, and a scan that runs while it is wanted.

use std::collections::HashMap;
use std::path::PathBuf;

use zbus::{ObjectPath, OwnedObjectPath, OwnedVariant};

use crate::{Bus, Error, Props, Result, SignalRule, Watch};

const SERVICE: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const BATTERY: &str = "org.bluez.Battery1";
const OBJECT_MANAGER: &str = "org.freedesktop.DBus.ObjectManager";

type Managed = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedVariant>>>;

/// What blocks Bluetooth: a switch on the computer, or a system setting.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Block {
    Software,
    Hardware,
}

#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Adapter {
    pub powered: bool,
    pub discoverable: bool,
    pub discovering: bool,
    /// The name other devices see; the computer's host name when BlueZ has none.
    pub alias: String,
}

#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Device {
    pub mac: String,
    pub name: String,
    pub paired: bool,
    pub connected: bool,
    pub trusted: bool,
    pub battery: Option<u8>,
    /// The freedesktop icon name BlueZ reports, such as `audio-headset`.
    pub icon: String,
}

#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct State {
    /// `None` when BlueZ has no controller.
    pub adapter: Option<Adapter>,
    pub blocked: Option<Block>,
    /// Sorted by name, case folded.
    pub devices: Vec<Device>,
}

/// BlueZ on a bus.
#[derive(Clone, Debug)]
pub struct Bluetooth {
    bus: Bus,
    bluetooth_class: PathBuf,
    rfkill_class: PathBuf,
    hostname_file: PathBuf,
}

impl Bluetooth {
    pub fn system() -> Result<Self> {
        Ok(Self::new(Bus::system()?))
    }

    pub fn new(bus: Bus) -> Self {
        Self {
            bus,
            bluetooth_class: "/sys/class/bluetooth".into(),
            rfkill_class: "/sys/class/rfkill".into(),
            hostname_file: "/etc/hostname".into(),
        }
    }

    /// The same, reading the kernel's views from other places. For tests.
    pub fn with_kernel_paths(
        mut self,
        bluetooth_class: impl Into<PathBuf>,
        rfkill_class: impl Into<PathBuf>,
        hostname_file: impl Into<PathBuf>,
    ) -> Self {
        self.bluetooth_class = bluetooth_class.into();
        self.rfkill_class = rfkill_class.into();
        self.hostname_file = hostname_file.into();
        self
    }

    /// Fires when an adapter or a device changes, appears or goes.
    pub fn watch(&self) -> Result<Watch> {
        self.bus.watch(&Self::signals())
    }

    /// The signals [`Bluetooth::watch`] listens to, for a caller that follows several services with one [`Watch`].
    pub fn signals() -> Vec<SignalRule> {
        vec![
            SignalRule::service(SERVICE, "/org/bluez"),
            SignalRule {
                sender: Some(SERVICE.into()),
                interface: Some(OBJECT_MANAGER.into()),
                ..SignalRule::default()
            },
        ]
    }

    fn managed(&self) -> Result<Managed> {
        self.bus
            .call(SERVICE, "/", OBJECT_MANAGER, "GetManagedObjects", &())
    }

    /// Whether the kernel has a Bluetooth controller. Without one the state
    /// is empty, without waiting on a service that will not answer.
    fn has_controller(&self) -> bool {
        std::fs::read_dir(&self.bluetooth_class).is_ok_and(|mut entries| entries.next().is_some())
    }

    fn radio_block(&self) -> Option<Block> {
        for entry in std::fs::read_dir(&self.rfkill_class).ok()?.flatten() {
            let path = entry.path();
            let kind = std::fs::read_to_string(path.join("type")).unwrap_or_default();
            if kind.trim() != "bluetooth" {
                continue;
            }
            let set = |name: &str| {
                std::fs::read_to_string(path.join(name)).is_ok_and(|value| value.trim() == "1")
            };
            if set("hard") {
                return Some(Block::Hardware);
            }
            if set("soft") {
                return Some(Block::Software);
            }
        }
        None
    }

    fn hostname(&self) -> String {
        std::fs::read_to_string(&self.hostname_file)
            .map(|name| name.trim().to_string())
            .unwrap_or_default()
    }

    /// The adapter and its devices.
    pub fn state(&self) -> Result<State> {
        let empty = State {
            adapter: None,
            blocked: None,
            devices: Vec::new(),
        };
        if !self.has_controller() {
            return Ok(empty);
        }
        let managed = self.managed()?;
        let props = |interfaces: &HashMap<String, HashMap<String, OwnedVariant>>, name: &str| {
            interfaces.get(name).map(|props| {
                Props(
                    props
                        .iter()
                        .filter_map(|(key, value)| Some((key.clone(), value.try_clone().ok()?)))
                        .collect(),
                )
            })
        };
        let mut adapters: Vec<(String, Props)> = managed
            .iter()
            .filter_map(|(path, interfaces)| Some((path.to_string(), props(interfaces, ADAPTER)?)))
            .collect();
        adapters.sort_by(|a, b| a.0.cmp(&b.0));
        let Some((adapter_path, adapter)) = adapters.into_iter().next() else {
            return Ok(empty);
        };
        let alias = adapter.string("Alias");
        let adapter_state = Adapter {
            powered: adapter.boolean("Powered"),
            discoverable: adapter.boolean("Discoverable"),
            discovering: adapter.boolean("Discovering"),
            alias: if alias.is_empty() {
                self.hostname()
            } else {
                alias
            },
        };
        let mut devices = Vec::new();
        for (path, interfaces) in &managed {
            let Some(device) = props(interfaces, DEVICE) else {
                continue;
            };
            if device.path("Adapter") != adapter_path {
                continue;
            }
            let battery =
                props(interfaces, BATTERY).and_then(|battery| battery.get::<u8>("Percentage"));
            let alias = device.string("Alias");
            devices.push(Device {
                mac: device.string("Address"),
                name: if alias.is_empty() {
                    device.string("Name")
                } else {
                    alias
                },
                paired: device.boolean("Paired"),
                connected: device.boolean("Connected"),
                trusted: device.boolean("Trusted"),
                battery,
                icon: device.string("Icon"),
            });
            let _ = path;
        }
        devices.sort_by_key(|device| device.name.to_lowercase());
        Ok(State {
            adapter: Some(adapter_state),
            blocked: self.radio_block(),
            devices,
        })
    }

    fn adapter_path(&self) -> Result<String> {
        let mut paths: Vec<String> = self
            .managed()?
            .into_iter()
            .filter(|(_, interfaces)| interfaces.contains_key(ADAPTER))
            .map(|(path, _)| path.to_string())
            .collect();
        paths.sort();
        paths
            .into_iter()
            .next()
            .ok_or_else(|| Error::not_found("No Bluetooth adapter"))
    }

    fn device_path(&self, mac: &str) -> Result<String> {
        Ok(format!(
            "{}/dev_{}",
            self.adapter_path()?,
            mac.replace(':', "_")
        ))
    }

    pub fn set_powered(&self, on: bool) -> Result<()> {
        let adapter = self.adapter_path()?;
        self.bus
            .set_property(SERVICE, &adapter, ADAPTER, "Powered", on)
    }

    pub fn set_discoverable(&self, on: bool) -> Result<()> {
        let adapter = self.adapter_path()?;
        self.bus
            .set_property(SERVICE, &adapter, ADAPTER, "Discoverable", on)
    }

    /// Set the device's alias; an empty one makes BlueZ show the device's own
    /// name again.
    pub fn rename(&self, mac: &str, alias: &str) -> Result<()> {
        let device = self.device_path(mac)?;
        self.bus
            .set_property(SERVICE, &device, DEVICE, "Alias", alias.to_string())
    }

    pub fn set_trusted(&self, mac: &str, on: bool) -> Result<()> {
        let device = self.device_path(mac)?;
        self.bus
            .set_property(SERVICE, &device, DEVICE, "Trusted", on)
    }

    /// Forget a device: unpair it and drop it from the adapter.
    pub fn remove(&self, mac: &str) -> Result<()> {
        let adapter = self.adapter_path()?;
        let device = self.device_path(mac)?;
        let device = ObjectPath::try_from(device.as_str())
            .map_err(|error| Error::invalid(error.to_string()))?;
        self.bus
            .call_unit(SERVICE, &adapter, ADAPTER, "RemoveDevice", &(device,))
    }

    pub fn connect(&self, mac: &str) -> Result<()> {
        let device = self.device_path(mac)?;
        self.bus.call_unit(SERVICE, &device, DEVICE, "Connect", &())
    }

    pub fn disconnect(&self, mac: &str) -> Result<()> {
        let device = self.device_path(mac)?;
        self.bus
            .call_unit(SERVICE, &device, DEVICE, "Disconnect", &())
    }

    /// Pair, then connect. Pairing that needs a passkey fails: nothing here
    /// answers BlueZ's agent requests.
    pub fn pair_and_connect(&self, mac: &str) -> Result<()> {
        let device = self.device_path(mac)?;
        self.bus.call_unit(SERVICE, &device, DEVICE, "Pair", &())?;
        self.bus.call_unit(SERVICE, &device, DEVICE, "Connect", &())
    }

    /// Start looking for devices, and make this computer visible to them. The
    /// scan runs until the returned [`Scan`] is dropped, which stops it and
    /// ends the visibility. BlueZ also ends it when this process goes.
    pub fn scan(&self) -> Result<Scan> {
        let adapter = self.adapter_path()?;
        // A computer other devices can pair with has to be visible. BlueZ's
        // own three minute limit would end it while a page is still open, so
        // it is lifted here and visibility is switched off again on drop.
        let _ = self
            .bus
            .set_property(SERVICE, &adapter, ADAPTER, "DiscoverableTimeout", 0u32);
        let _ = self
            .bus
            .set_property(SERVICE, &adapter, ADAPTER, "Discoverable", true);
        self.bus
            .call_unit(SERVICE, &adapter, ADAPTER, "StartDiscovery", &())?;
        Ok(Scan {
            bus: self.bus.clone(),
            adapter,
        })
    }
}

/// A running scan. Dropping it stops the scan and the visibility.
pub struct Scan {
    bus: Bus,
    adapter: String,
}

impl Drop for Scan {
    fn drop(&mut self) {
        let _ = self
            .bus
            .call_unit(SERVICE, &self.adapter, ADAPTER, "StopDiscovery", &());
        let _ = self
            .bus
            .set_property(SERVICE, &self.adapter, ADAPTER, "Discoverable", false);
    }
}
