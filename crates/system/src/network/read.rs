//! Reading NetworkManager: the overview and the Wi-Fi lists.

use std::collections::HashMap;

use zbus::zvariant::{OwnedObjectPath, OwnedValue};

use super::{NetworkManager, ROOT, SERVICE, SETTINGS, types::*};
use crate::{Error, Props, Result};

const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIRED: &str = "org.freedesktop.NetworkManager.Device.Wired";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const ACCESS_POINT: &str = "org.freedesktop.NetworkManager.AccessPoint";
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const CONNECTION: &str = "org.freedesktop.NetworkManager.Settings.Connection";

/// `a{sa{sv}}`: a connection's settings.
pub(crate) type ConnectionSettings = HashMap<String, HashMap<String, OwnedValue>>;

/// A connection profile with its settings, as NetworkManager keeps it.
pub(crate) struct Profile {
    pub path: String,
    pub settings: ConnectionSettings,
}

impl Profile {
    fn value(&self, section: &str, key: &str) -> Option<&OwnedValue> {
        self.settings.get(section)?.get(key)
    }

    pub fn string(&self, section: &str, key: &str) -> String {
        self.value(section, key)
            .and_then(|value| value.downcast_ref::<&str>().ok().map(str::to_string))
            .unwrap_or_default()
    }

    pub fn bytes(&self, section: &str, key: &str) -> Vec<u8> {
        self.value(section, key)
            .and_then(|value| Vec::<u8>::try_from(value.try_clone().ok()?).ok())
            .unwrap_or_default()
    }

    pub fn boolean(&self, section: &str, key: &str, default: bool) -> bool {
        self.value(section, key)
            .and_then(|value| value.downcast_ref::<bool>().ok())
            .unwrap_or(default)
    }

    pub fn int(&self, section: &str, key: &str, default: i64) -> i64 {
        let Some(value) = self.value(section, key) else {
            return default;
        };
        value
            .downcast_ref::<i32>()
            .map(i64::from)
            .or_else(|_| value.downcast_ref::<u32>().map(i64::from))
            .unwrap_or(default)
    }

    pub fn id(&self) -> String {
        self.string("connection", "id")
    }

    pub fn uuid(&self) -> String {
        self.string("connection", "uuid")
    }

    pub fn kind(&self) -> String {
        self.string("connection", "type")
    }
}

/// An active connection.
pub(crate) struct Active {
    pub path: String,
    pub uuid: String,
    pub id: String,
    pub state: u32,
    pub devices: Vec<String>,
}

impl NetworkManager {
    fn nm_props(&self, path: &str, interface: &str) -> Result<Props> {
        self.bus.get_all(SERVICE, path, interface)
    }

    pub(crate) fn profiles(&self) -> Result<Vec<Profile>> {
        let paths: Vec<OwnedObjectPath> = self.bus.call(
            SERVICE,
            SETTINGS,
            "org.freedesktop.NetworkManager.Settings",
            "ListConnections",
            &(),
        )?;
        let mut profiles = Vec::new();
        for path in paths {
            let path = path.to_string();
            // A profile deleted between the two calls is skipped.
            let Ok(settings) = self.bus.call::<_, ConnectionSettings>(
                SERVICE,
                &path,
                CONNECTION,
                "GetSettings",
                &(),
            ) else {
                continue;
            };
            profiles.push(Profile { path, settings });
        }
        Ok(profiles)
    }

    pub(crate) fn actives(&self) -> Result<Vec<Active>> {
        let paths: Vec<OwnedObjectPath> =
            self.bus
                .get_property(SERVICE, ROOT, SERVICE, "ActiveConnections")?;
        let mut actives = Vec::new();
        for path in paths {
            let path = path.to_string();
            let Ok(props) = self.nm_props(&path, ACTIVE) else {
                continue;
            };
            actives.push(Active {
                uuid: props.string("Uuid"),
                id: props.string("Id"),
                state: props.u32("State"),
                devices: props
                    .get::<Vec<OwnedObjectPath>>("Devices")
                    .unwrap_or_default()
                    .iter()
                    .map(|path| path.to_string())
                    .collect(),
                path,
            });
        }
        Ok(actives)
    }

    pub(crate) fn device_paths(&self) -> Result<Vec<String>> {
        let paths: Vec<OwnedObjectPath> =
            self.bus
                .call(SERVICE, ROOT, SERVICE, "GetAllDevices", &())?;
        Ok(paths.iter().map(|path| path.to_string()).collect())
    }

    /// Everything about NetworkManager at once: radios, devices and VPN
    /// profiles. An error means NetworkManager could not be asked.
    pub fn overview(&self) -> Result<Overview> {
        let root = self.nm_props(ROOT, SERVICE)?;
        let state = match root.u32("State") {
            10 => "asleep",
            20 => "disconnected",
            30 => "disconnecting",
            40 => "connecting",
            50 => "connected (local only)",
            60 => "connected (site only)",
            70 => "connected",
            _ => "unknown",
        };
        let connectivity = match root.u32("Connectivity") {
            1 => "none",
            2 => "portal",
            3 => "limited",
            4 => "full",
            _ => "unknown",
        };
        let actives = self.actives().unwrap_or_default();
        let mut devices = Vec::new();
        let mut wifi_seen = false;
        let mut wwan_seen = false;
        for path in self.device_paths()? {
            let Ok(device) = self.read_device(&path, &actives) else {
                continue;
            };
            wifi_seen |= device.kind == DeviceKind::Wifi;
            wwan_seen |= device.kind == DeviceKind::Modem;
            devices.push(device);
        }
        // `RadioFlags` (NetworkManager 1.38) says which radios exist; before
        // that, a radio exists when a device of its kind does.
        let flags = root.get::<u32>("RadioFlags");
        let radio = |hardware: &str, seen: bool, bit: u32| {
            let present = flags.map_or(seen, |flags| flags & bit != 0);
            if !present {
                "missing"
            } else if root.boolean(hardware) {
                "enabled"
            } else {
                "disabled"
            }
        };
        let wifi_hw = radio("WirelessHardwareEnabled", wifi_seen, 1).to_string();
        let wwan_hw = radio("WwanHardwareEnabled", wwan_seen, 2).to_string();
        let vpns = self.vpn_profiles(&actives).unwrap_or_default();
        devices.retain(|device| device.kind != DeviceKind::Other);
        // Container and VM links (veth pairs and the like) are Ethernet to
        // NetworkManager, but they have no hardware behind them: the kernel
        // gives a physical adapter a `device` link and a virtual one none.
        devices.retain(|device| {
            device.kind != DeviceKind::Ethernet
                || self.net_class.join(&device.name).join("device").exists()
        });
        Ok(Overview {
            state: state.to_string(),
            connectivity: connectivity.to_string(),
            wifi_hw,
            wifi_on: root.boolean("WirelessEnabled"),
            wwan_hw,
            wwan_on: root.boolean("WwanEnabled"),
            airplane: self.airplane(),
            devices,
            vpns,
        })
    }

    fn read_device(&self, path: &str, actives: &[Active]) -> Result<Device> {
        let props = self.nm_props(path, DEVICE)?;
        let kind = DeviceKind::from_nm(props.u32("DeviceType"));
        let state = match props.u32("State") {
            10 => "unmanaged",
            20 => "unavailable",
            30 => "disconnected",
            40 => "connecting (prepare)",
            50 => "connecting (configuring)",
            60 => "connecting (need authentication)",
            70 => "connecting (getting IP configuration)",
            80 => "connecting (checking IP connectivity)",
            90 => "connecting (starting secondary connections)",
            100 => "connected",
            110 => "deactivating",
            120 => "connection failed",
            _ => "unknown",
        };
        let active_path = props.path("ActiveConnection");
        let active = actives.iter().find(|active| active.path == active_path);
        let wired = if kind == DeviceKind::Ethernet {
            self.nm_props(path, WIRED).ok()
        } else {
            None
        };
        let hwaddr = {
            let base = props.string("HwAddress");
            if !base.is_empty() {
                base
            } else if let Some(wired) = &wired {
                wired.string("HwAddress")
            } else if kind == DeviceKind::Wifi {
                self.nm_props(path, WIRELESS)
                    .map(|wireless| wireless.string("HwAddress"))
                    .unwrap_or_default()
            } else {
                String::new()
            }
        };
        let speed = wired
            .as_ref()
            .map(|wired| wired.u32("Speed"))
            .filter(|speed| *speed > 0);
        let carrier = wired
            .as_ref()
            .map_or(true, |wired| wired.get::<bool>("Carrier").unwrap_or(true));
        let mtu = Some(props.u32("Mtu")).filter(|mtu| *mtu > 0);

        let mut device = Device {
            name: props.string("Interface"),
            kind,
            state: state.to_string(),
            connection: active.map(|a| a.id.clone()).unwrap_or_default(),
            uuid: active.map(|a| a.uuid.clone()).unwrap_or_default(),
            hwaddr,
            speed,
            carrier,
            mtu,
            ipv4: Vec::new(),
            ipv6: Vec::new(),
            gateway4: String::new(),
            gateway6: String::new(),
            dns: Vec::new(),
        };
        let ip4 = props.path("Ip4Config");
        if ip4.len() > 1 {
            if let Ok(config) = self.nm_props(&ip4, "org.freedesktop.NetworkManager.IP4Config") {
                for entry in address_data(&config, "AddressData") {
                    if let (Some(address), Some(prefix)) =
                        (entry.get("address"), entry.get("prefix"))
                    {
                        device.ipv4.push(format!("{address}/{prefix}"));
                    }
                }
                device.gateway4 = config.string("Gateway");
                device.dns = address_data(&config, "NameserverData")
                    .iter()
                    .filter_map(|entry| entry.get("address").cloned())
                    .collect();
            }
        }
        let ip6 = props.path("Ip6Config");
        if ip6.len() > 1 {
            if let Ok(config) = self.nm_props(&ip6, "org.freedesktop.NetworkManager.IP6Config") {
                for entry in address_data(&config, "AddressData") {
                    if let (Some(address), Some(prefix)) =
                        (entry.get("address"), entry.get("prefix"))
                    {
                        device.ipv6.push(format!("{address}/{prefix}"));
                    }
                }
                device.gateway6 = config.string("Gateway");
            }
        }
        Ok(device)
    }

    /// The saved profiles of the kinds a person switches on and off, with the
    /// device each runs on.
    pub fn connections(&self) -> Result<Vec<Connection>> {
        let actives = self.actives().unwrap_or_default();
        let mut found = Vec::new();
        for profile in self.profiles()? {
            let kind = profile.kind();
            if !matches!(
                kind.as_str(),
                "802-11-wireless"
                    | "802-3-ethernet"
                    | "vpn"
                    | "wireguard"
                    | "tun"
                    | "gsm"
                    | "cdma"
                    | "bluetooth"
            ) {
                continue;
            }
            let uuid = profile.uuid();
            let device = actives
                .iter()
                .find(|active| active.uuid == uuid)
                .and_then(|active| active.devices.first())
                .and_then(|path| {
                    self.bus
                        .get_property::<String>(SERVICE, path, DEVICE, "Interface")
                        .ok()
                })
                .unwrap_or_default();
            found.push(Connection {
                name: profile.id(),
                uuid,
                kind,
                device,
            });
        }
        Ok(found)
    }

    fn vpn_profiles(&self, actives: &[Active]) -> Result<Vec<Vpn>> {
        let mut vpns = Vec::new();
        for profile in self.profiles()? {
            let kind = match profile.kind().as_str() {
                "wireguard" => VpnKind::WireGuard,
                "vpn" => VpnKind::Plugin(profile.string("vpn", "service-type")),
                _ => continue,
            };
            let uuid = profile.uuid();
            let active = actives.iter().find(|active| active.uuid == uuid);
            let activating = active.is_some_and(|active| active.state == 1);
            let device = active
                .and_then(|active| active.devices.first())
                .and_then(|path| {
                    self.bus
                        .get_property::<String>(SERVICE, path, DEVICE, "Interface")
                        .ok()
                })
                .unwrap_or_default();
            vpns.push(Vpn {
                name: profile.id(),
                uuid,
                kind,
                active: active.is_some() && !activating,
                activating,
                device,
                autoconnect: profile.boolean("connection", "autoconnect", true),
            });
        }
        Ok(vpns)
    }

    /// The Wi-Fi lists: networks in range from NetworkManager's cached scan
    /// (a fresh scan can take seconds; see [`NetworkManager::rescan`]) and
    /// the saved profiles. With the radio off or blocked only the saved
    /// profiles are read.
    pub fn wifi(&self) -> Result<Wifi> {
        let root = self.nm_props(ROOT, SERVICE)?;
        let usable = root.boolean("WirelessEnabled") && root.boolean("WirelessHardwareEnabled");
        let saved = self.saved_wifi()?;
        let networks = if usable {
            self.networks_in_range(|ssid| {
                saved
                    .iter()
                    .any(|profile| !profile.ap && profile.ssid == ssid)
            })?
        } else {
            Vec::new()
        };
        Ok(Wifi { networks, saved })
    }

    fn saved_wifi(&self) -> Result<Vec<Saved>> {
        let actives = self.actives().unwrap_or_default();
        let mut saved: Vec<Saved> = self
            .profiles()?
            .into_iter()
            .filter(|profile| profile.kind() == "802-11-wireless")
            .map(|profile| {
                let uuid = profile.uuid();
                Saved {
                    name: profile.id(),
                    ssid: String::from_utf8_lossy(&profile.bytes("802-11-wireless", "ssid"))
                        .into_owned(),
                    autoconnect: profile.boolean("connection", "autoconnect", true),
                    priority: profile.int("connection", "autoconnect-priority", 0) as i32,
                    ap: profile.string("802-11-wireless", "mode") == "ap",
                    active: actives.iter().any(|active| active.uuid == uuid),
                    key_mgmt: profile.string("802-11-wireless-security", "key-mgmt"),
                    metered: match profile.int("connection", "metered", 0) {
                        1 => "yes",
                        2 => "no",
                        3 => "guess-yes",
                        4 => "guess-no",
                        _ => "unknown",
                    }
                    .to_string(),
                    band: profile.string("802-11-wireless", "band"),
                    uuid,
                }
            })
            .collect();
        saved.sort_by_key(|saved| saved.name.to_lowercase());
        Ok(saved)
    }

    /// One access point, as the rows of `nmcli device wifi list` had it.
    pub(crate) fn access_point(&self, path: &str, joined: &str) -> Result<AccessPoint> {
        let props = self.nm_props(path, ACCESS_POINT)?;
        let ssid =
            String::from_utf8_lossy(&props.get::<Vec<u8>>("Ssid").unwrap_or_default()).into_owned();
        let flags = props.u32("Flags");
        let wpa = props.u32("WpaFlags");
        let rsn = props.u32("RsnFlags");
        let mut words = Vec::new();
        if flags & 1 != 0 && wpa == 0 && rsn == 0 {
            words.push("WEP");
        }
        if wpa != 0 {
            words.push("WPA1");
        }
        if rsn & 0x100 != 0 {
            words.push("WPA2");
        }
        if rsn & 0x400 != 0 {
            words.push("WPA3");
        }
        if rsn & 0x1800 != 0 {
            words.push("OWE");
        }
        if (wpa | rsn) & 0x200 != 0 {
            words.push("802.1X");
        }
        let rate = props.u32("MaxBitrate") / 1000;
        Ok(AccessPoint {
            path: path.to_string(),
            ssid,
            signal: props.get::<u8>("Strength").unwrap_or(0).min(100),
            security: Security::parse(&words.join(" ")),
            wpa,
            rsn,
            privacy: flags & 1 != 0,
            in_use: !joined.is_empty() && joined == path,
            band: band_label(props.u32("Frequency")),
            rate: if rate > 0 {
                format!("{rate} Mbit/s")
            } else {
                String::new()
            },
            bssid: props.string("HwAddress"),
        })
    }

    /// Every access point every Wi-Fi device sees, with the device it sees it on.
    pub(crate) fn access_points(&self) -> Result<Vec<(String, AccessPoint)>> {
        let mut all = Vec::new();
        for device in self.device_paths()? {
            let Ok(kind) = self
                .bus
                .get_property::<u32>(SERVICE, &device, DEVICE, "DeviceType")
            else {
                continue;
            };
            if DeviceKind::from_nm(kind) != DeviceKind::Wifi {
                continue;
            }
            let Ok(wireless) = self.nm_props(&device, WIRELESS) else {
                continue;
            };
            let joined = wireless.path("ActiveAccessPoint");
            let paths: Vec<OwnedObjectPath> =
                self.bus
                    .call(SERVICE, &device, WIRELESS, "GetAllAccessPoints", &())?;
            for path in paths {
                if let Ok(point) = self.access_point(path.as_str(), &joined) {
                    all.push((device.clone(), point));
                }
            }
        }
        Ok(all)
    }

    fn networks_in_range(&self, is_saved: impl Fn(&str) -> bool) -> Result<Vec<Network>> {
        let mut networks: Vec<Network> = Vec::new();
        for (_, point) in self.access_points()? {
            if point.ssid.is_empty() {
                continue;
            }
            let candidate = Network {
                saved: is_saved(&point.ssid),
                ssid: point.ssid,
                signal: point.signal,
                security: point.security,
                in_use: point.in_use,
                band: point.band,
                rate: point.rate,
                bssid: point.bssid,
            };
            match networks
                .iter_mut()
                .find(|network| network.ssid == candidate.ssid)
            {
                Some(network) => {
                    if candidate.in_use || (!network.in_use && candidate.signal > network.signal) {
                        *network = candidate;
                    }
                }
                None => networks.push(candidate),
            }
        }
        // Sorted by name alone. A rescan changes signal and connection, and a
        // sort on either would reorder rows on screen while the list is open.
        networks.sort_by(|a, b| a.ssid.cmp(&b.ssid));
        Ok(networks)
    }

    /// The path of the connection with `uuid`.
    pub(crate) fn profile_by_uuid(&self, uuid: &str) -> Result<String> {
        let path: OwnedObjectPath = self.bus.call(
            SERVICE,
            SETTINGS,
            "org.freedesktop.NetworkManager.Settings",
            "GetConnectionByUuid",
            &(uuid,),
        )?;
        Ok(path.to_string())
    }

    /// The path of the first connection named `id`.
    pub(crate) fn profile_by_id(&self, id: &str) -> Result<String> {
        self.profiles()?
            .into_iter()
            .find(|profile| profile.id() == id)
            .map(|profile| profile.path)
            .ok_or_else(|| Error::not_found(format!("unknown connection '{id}'")))
    }
}

/// One access point with the fields the joins need.
pub(crate) struct AccessPoint {
    pub path: String,
    pub ssid: String,
    pub signal: u8,
    pub security: Security,
    pub wpa: u32,
    pub rsn: u32,
    pub privacy: bool,
    pub in_use: bool,
    pub band: String,
    pub rate: String,
    pub bssid: String,
}

/// `AddressData` or `NameserverData` (`aa{sv}`) as address and prefix strings.
/// The older `Addresses` and `Nameservers` are not read.
fn address_data(props: &Props, key: &str) -> Vec<HashMap<&'static str, String>> {
    let Some(value) = props.0.get(key).and_then(|value| value.try_clone().ok()) else {
        return Vec::new();
    };
    let Ok(entries) = Vec::<HashMap<String, OwnedValue>>::try_from(value) else {
        return Vec::new();
    };
    entries
        .into_iter()
        .map(|entry| {
            let mut out = HashMap::new();
            if let Some(address) = entry
                .get("address")
                .and_then(|value| value.downcast_ref::<&str>().ok())
            {
                out.insert("address", address.to_string());
            }
            if let Some(prefix) = entry
                .get("prefix")
                .and_then(|value| value.downcast_ref::<u32>().ok())
            {
                out.insert("prefix", prefix.to_string());
            }
            out
        })
        .collect()
}
