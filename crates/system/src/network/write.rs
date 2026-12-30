//! Changing NetworkManager: radios, joining, bringing profiles up and down,
//! forgetting.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::time::Duration;

use zbus::{ObjectPath, OwnedObjectPath, OwnedVariant, Variant};

use super::read::AccessPoint;
use super::types::*;
use super::{NetworkManager, ROOT, SERVICE, SETTINGS};
use crate::{Error, Result};

/// How long a join or an activation may take before it counts as failed.
pub const CONNECT: Duration = Duration::from_secs(60);
/// Taking a connection down releases its DHCP lease, which is not instant.
pub const DOWN: Duration = Duration::from_secs(20);

const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const CONNECTION: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const SETTINGS_IFACE: &str = "org.freedesktop.NetworkManager.Settings";

type NewSettings = HashMap<String, HashMap<String, Variant<'static>>>;

fn path(text: &str) -> Result<ObjectPath<'_>> {
    ObjectPath::try_from(text).map_err(|error| Error::invalid(error.to_string()))
}

fn section(entries: Vec<(&str, Variant<'static>)>) -> HashMap<String, Variant<'static>> {
    entries
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .collect()
}

/// A random (version 4) UUID.
fn new_uuid() -> String {
    let mut bytes = [0u8; 16];
    let filled = std::fs::File::open("/dev/urandom")
        .and_then(|mut file| std::io::Read::read_exact(&mut file, &mut bytes))
        .is_ok();
    if !filled {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        bytes.copy_from_slice(&nanos.to_le_bytes());
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: Vec<String> = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        hex[0..4].concat(),
        hex[4..6].concat(),
        hex[6..8].concat(),
        hex[8..10].concat(),
        hex[10..16].concat()
    )
}

fn wifi_profile(ssid: &str, hidden: bool) -> NewSettings {
    let mut wireless = vec![("ssid", Variant::from(ssid.as_bytes().to_vec()))];
    if hidden {
        wireless.push(("hidden", Variant::from(true)));
    }
    let mut settings = NewSettings::new();
    settings.insert(
        "connection".into(),
        section(vec![
            ("id", Variant::from(ssid.to_string())),
            ("uuid", Variant::from(new_uuid())),
            ("type", Variant::from("802-11-wireless".to_string())),
        ]),
    );
    settings.insert("802-11-wireless".into(), section(wireless));
    settings
}

fn psk_security(key_mgmt: &str, password: &str) -> HashMap<String, Variant<'static>> {
    section(vec![
        ("key-mgmt", Variant::from(key_mgmt.to_string())),
        ("psk", Variant::from(password.to_string())),
    ])
}

/// Where the kernel lists its radio kill switches.
pub const RFKILL_CLASS: &str = "/sys/class/rfkill";
/// The device that blocks and unblocks them.
pub const RFKILL_DEVICE: &str = "/dev/rfkill";

/// True when the kernel has every radio blocked in software: the airplane
/// state. Each radio reports a `soft` flag under `class`
/// ([`RFKILL_CLASS`]); airplane mode is on only when there is at least one
/// radio and all of them are blocked.
pub fn airplane_blocked(class: &std::path::Path) -> bool {
    let Ok(entries) = std::fs::read_dir(class) else {
        return false;
    };
    let mut any = false;
    for entry in entries.flatten() {
        let soft = std::fs::read_to_string(entry.path().join("soft")).unwrap_or_default();
        any = true;
        if soft.trim() != "1" {
            return false;
        }
    }
    any
}

/// Turn airplane mode on or off: block or unblock every radio the kernel
/// knows about, as `rfkill block all` does, by writing an `rfkill_event` to
/// `device` ([`RFKILL_DEVICE`]).
pub fn set_airplane_mode(device: &std::path::Path, on: bool) -> Result<()> {
    // struct rfkill_event { __u32 idx; __u8 type; __u8 op; __u8 soft, hard; }
    const RFKILL_TYPE_ALL: u8 = 0;
    const RFKILL_OP_CHANGE_ALL: u8 = 3;
    let mut event = [0u8; 8];
    event[4] = RFKILL_TYPE_ALL;
    event[5] = RFKILL_OP_CHANGE_ALL;
    event[6] = u8::from(on);
    let mut device = std::fs::OpenOptions::new().write(true).open(device)?;
    device.write_all(&event)?;
    Ok(())
}

impl NetworkManager {
    /// Turn the Wi-Fi radio on or off.
    pub fn set_wifi_enabled(&self, on: bool) -> Result<()> {
        self.bus
            .set_property(SERVICE, ROOT, SERVICE, "WirelessEnabled", on)
    }

    /// Turn the mobile broadband radio on or off.
    pub fn set_wwan_enabled(&self, on: bool) -> Result<()> {
        self.bus
            .set_property(SERVICE, ROOT, SERVICE, "WwanEnabled", on)
    }

    /// [`airplane_blocked`] on this manager's rfkill directory.
    pub fn airplane(&self) -> bool {
        airplane_blocked(&self.rfkill_class)
    }

    /// [`set_airplane_mode`] on this manager's rfkill device.
    pub fn set_airplane(&self, on: bool) -> Result<()> {
        set_airplane_mode(&self.rfkill_device, on)
    }

    /// Ask every Wi-Fi radio for a fresh scan. A scan that cannot start (a
    /// busy radio) is not an error: the list stays as it was.
    pub fn rescan(&self) {
        let Ok(devices) = self.device_paths() else {
            return;
        };
        for device in devices {
            if self
                .bus
                .get_property::<u32>(SERVICE, &device, DEVICE, "DeviceType")
                .is_ok_and(|kind| DeviceKind::from_nm(kind) == DeviceKind::Wifi)
            {
                let options: HashMap<String, Variant<'_>> = HashMap::new();
                let _ = self
                    .bus
                    .call_unit(SERVICE, &device, WIRELESS, "RequestScan", &(options,));
            }
        }
    }

    fn device_by_name(&self, name: &str) -> Result<String> {
        for device in self.device_paths()? {
            if self
                .bus
                .get_property::<String>(SERVICE, &device, DEVICE, "Interface")
                .is_ok_and(|interface| interface == name)
            {
                return Ok(device);
            }
        }
        Err(Error::not_found(format!("Device '{name}' not found")))
    }

    /// Activate the profile at `profile` on `device` (`/` lets NetworkManager
    /// choose) and wait until it is up.
    fn activate(&self, profile: &str, device: &str, timeout: Duration) -> Result<()> {
        let stream = self.activation_stream()?;
        let active: OwnedObjectPath = self.bus.call(
            SERVICE,
            ROOT,
            SERVICE,
            "ActivateConnection",
            &(path(profile)?, path(device)?, path("/")?),
        )?;
        self.wait_activated(stream, active.as_str(), timeout)
    }

    /// Bring the saved profile with `uuid` up.
    pub fn connect_saved(&self, uuid: &str) -> Result<()> {
        let profile = self.profile_by_uuid(uuid)?;
        self.activate(&profile, "/", CONNECT)
    }

    /// Bring the profile named `id` up, waiting up to `timeout`.
    pub fn up_by_id(&self, id: &str, timeout: Duration) -> Result<()> {
        let profile = self.profile_by_id(id)?;
        self.activate(&profile, "/", timeout)
    }

    /// Bring the profile with `uuid` up, waiting up to `timeout`.
    pub fn up_by_uuid(&self, uuid: &str, timeout: Duration) -> Result<()> {
        let profile = self.profile_by_uuid(uuid)?;
        self.activate(&profile, "/", timeout)
    }

    /// Bring the profile `profile_id` up on the device `interface`.
    pub fn up_on_device(&self, id: &str, interface: &str, timeout: Duration) -> Result<()> {
        let profile = self.profile_by_id(id)?;
        let device = self.device_by_name(interface)?;
        self.activate(&profile, &device, timeout)
    }

    fn deactivate(&self, uuid: &str) -> Result<()> {
        let active = self
            .actives()?
            .into_iter()
            .find(|active| active.uuid == uuid)
            .ok_or_else(|| Error::not_found(format!("'{uuid}' is not an active connection")))?;
        self.bus.call_unit(
            SERVICE,
            ROOT,
            SERVICE,
            "DeactivateConnection",
            &(path(&active.path)?,),
        )?;
        self.wait_gone(&active.path, DOWN)
    }

    /// Take the connection with `uuid` down.
    pub fn disconnect(&self, uuid: &str) -> Result<()> {
        self.deactivate(uuid)
    }

    /// Take the connection named `id` down.
    pub fn down_by_id(&self, id: &str) -> Result<()> {
        let uuid = self
            .profiles()?
            .into_iter()
            .find(|profile| profile.id() == id)
            .map(|profile| profile.uuid())
            .ok_or_else(|| Error::not_found(format!("unknown connection '{id}'")))?;
        self.deactivate(&uuid)
    }

    /// Delete a saved profile, and with it the password.
    pub fn forget(&self, uuid: &str) -> Result<()> {
        let profile = self.profile_by_uuid(uuid)?;
        self.bus
            .call_unit(SERVICE, &profile, CONNECTION, "Delete", &())
    }

    /// Delete the profile named `id`.
    pub fn delete_by_id(&self, id: &str) -> Result<()> {
        let profile = self.profile_by_id(id)?;
        self.bus
            .call_unit(SERVICE, &profile, CONNECTION, "Delete", &())
    }

    /// Connect (`on`) or disconnect a device, as `nmcli device connect` and
    /// `nmcli device disconnect` do.
    pub fn set_device_connected(&self, name: &str, on: bool) -> Result<()> {
        let device = self.device_by_name(name)?;
        if on {
            let stream = self.activation_stream()?;
            let active: OwnedObjectPath = self.bus.call(
                SERVICE,
                ROOT,
                SERVICE,
                "ActivateConnection",
                &(path("/")?, path(&device)?, path("/")?),
            )?;
            self.wait_activated(stream, active.as_str(), CONNECT)
        } else {
            self.bus
                .call_unit(SERVICE, &device, DEVICE, "Disconnect", &())
        }
    }

    /// The secret a saved Wi-Fi profile holds: its WEP key or its WPA
    /// password. `Ok(None)` when the profile stores none (an open network, or
    /// a secret kept by a keyring agent).
    pub fn saved_secret(&self, uuid: &str, key_mgmt: &str) -> Result<Option<String>> {
        let key = match key_mgmt {
            "none" => "wep-key0",
            "" | "wpa-eap" | "wpa-eap-suite-b-192" | "owe" => return Ok(None),
            // Both WPA2 and WPA3 keep the password in `psk`.
            _ => "psk",
        };
        let profile = self.profile_by_uuid(uuid)?;
        let secrets: HashMap<String, HashMap<String, OwnedVariant>> = self.bus.call(
            SERVICE,
            &profile,
            CONNECTION,
            "GetSecrets",
            &("802-11-wireless-security",),
        )?;
        let secret = secrets
            .get("802-11-wireless-security")
            .and_then(|section| section.get(key))
            .and_then(|value| value.downcast_ref::<&str>().ok())
            .unwrap_or_default();
        Ok((!secret.is_empty()).then(|| secret.to_string()))
    }

    fn wifi_uuids(&self) -> HashSet<String> {
        self.profiles()
            .map(|profiles| {
                profiles
                    .into_iter()
                    .filter(|profile| profile.kind() == "802-11-wireless")
                    .map(|profile| profile.uuid())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Run a join that may create a profile, and when it fails remove what it
    /// created: a failed join keeps its profile, with the wrong password in
    /// it, and the network would then read as saved.
    fn join_cleaning_up(&self, join: impl FnOnce() -> Result<()>) -> Result<()> {
        let before = self.wifi_uuids();
        match join() {
            Ok(()) => Ok(()),
            Err(error) => {
                for uuid in self.wifi_uuids().difference(&before) {
                    let _ = self.forget(uuid);
                }
                Err(error)
            }
        }
    }

    fn best_access_point(&self, ssid: &str) -> Result<(String, AccessPoint)> {
        self.access_points()?
            .into_iter()
            .filter(|(_, point)| point.ssid == ssid)
            .max_by_key(|(_, point)| (point.in_use, point.signal))
            .ok_or_else(|| Error::not_found(format!("No network with SSID '{ssid}' found.")))
    }

    fn add_and_activate(&self, settings: NewSettings, device: &str, specific: &str) -> Result<()> {
        let stream = self.activation_stream()?;
        let (_, active): (OwnedObjectPath, OwnedObjectPath) = self.bus.call(
            SERVICE,
            ROOT,
            SERVICE,
            "AddAndActivateConnection",
            &(settings, path(device)?, path(specific)?),
        )?;
        self.wait_activated(stream, active.as_str(), CONNECT)
    }

    /// Join a network that is not saved yet; `password` is `None` for an open
    /// one. A profile named after the network is saved.
    pub fn connect_new(&self, ssid: &str, password: Option<&str>) -> Result<()> {
        self.join_cleaning_up(|| {
            let (device, point) = self.best_access_point(ssid)?;
            let mut settings = wifi_profile(ssid, false);
            if let Some(password) = password {
                let security = if point.privacy && point.wpa == 0 && point.rsn == 0 {
                    section(vec![
                        ("key-mgmt", Variant::from("none".to_string())),
                        ("wep-key0", Variant::from(password.to_string())),
                        ("wep-key-type", Variant::from(1u32)),
                    ])
                } else if point.rsn & 0x400 != 0 && point.rsn & 0x100 == 0 {
                    psk_security("sae", password)
                } else if point.rsn & 0x1800 != 0 && point.rsn & 0x100 == 0 {
                    section(vec![("key-mgmt", Variant::from("owe".to_string()))])
                } else {
                    psk_security("wpa-psk", password)
                };
                settings.insert("802-11-wireless-security".into(), security);
            }
            self.add_and_activate(settings, &device, &point.path)
        })
    }

    /// Join a hidden network. It cannot be scanned, so the profile is written
    /// with the security the person chose, then brought up.
    pub fn connect_hidden(
        &self,
        ssid: &str,
        security: HiddenSecurity,
        password: &str,
    ) -> Result<()> {
        self.join_cleaning_up(|| {
            let mut settings = wifi_profile(ssid, true);
            if let Some(key_mgmt) = security.key_mgmt() {
                settings.insert(
                    "802-11-wireless-security".into(),
                    psk_security(key_mgmt, password),
                );
            }
            self.add_and_up(settings)
        })
    }

    /// Join an 802.1X network with a user name and password (PEAP with
    /// MSCHAPv2, the method most schools and companies use), checking the
    /// server against the system's certificate authorities.
    pub fn connect_enterprise(&self, ssid: &str, user: &str, password: &str) -> Result<()> {
        self.join_cleaning_up(|| {
            let mut settings = wifi_profile(ssid, false);
            settings.insert(
                "802-11-wireless-security".into(),
                section(vec![("key-mgmt", Variant::from("wpa-eap".to_string()))]),
            );
            settings.insert(
                "802-1x".into(),
                section(vec![
                    ("eap", Variant::from(vec!["peap".to_string()])),
                    ("phase2-auth", Variant::from("mschapv2".to_string())),
                    ("identity", Variant::from(user.to_string())),
                    ("password", Variant::from(password.to_string())),
                    ("system-ca-certs", Variant::from(true)),
                ]),
            );
            self.add_and_up(settings)
        })
    }

    /// Save a profile and bring it up on whichever device NetworkManager picks.
    fn add_and_up(&self, settings: NewSettings) -> Result<()> {
        let profile: OwnedObjectPath = self.bus.call(
            SERVICE,
            SETTINGS,
            SETTINGS_IFACE,
            "AddConnection",
            &(settings,),
        )?;
        self.activate(profile.as_str(), "/", CONNECT)
    }
}
