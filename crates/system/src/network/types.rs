//! What NetworkManager says, as plain data. No strings meant for a person:
//! callers write their own labels.

/// The kind of a network device.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum DeviceKind {
    Ethernet,
    Wifi,
    /// A mobile broadband modem (`gsm` or `cdma`).
    Modem,
    WireGuard,
    Tun,
    Other,
}

impl DeviceKind {
    /// From `NMDeviceType`.
    pub(crate) fn from_nm(device_type: u32) -> Self {
        match device_type {
            1 => Self::Ethernet,
            2 => Self::Wifi,
            8 => Self::Modem,
            29 => Self::WireGuard,
            // NM_DEVICE_TYPE_TUN and NM_DEVICE_TYPE_IP_TUNNEL.
            16 | 12 => Self::Tun,
            _ => Self::Other,
        }
    }
}

/// One network device and what is live on it.
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Device {
    pub name: String,
    pub kind: DeviceKind,
    /// `connected`, `disconnected`, `unavailable`, `connecting (config)`, ...
    pub state: String,
    /// The active connection's name; empty when there is none.
    pub connection: String,
    pub uuid: String,
    pub hwaddr: String,
    /// Link speed in Mbit/s, when the device reports one.
    pub speed: Option<u32>,
    /// Whether a cable is plugged in (wired devices); true when unknown.
    pub carrier: bool,
    pub mtu: Option<u32>,
    /// Addresses with their prefix, such as `192.168.0.72/24`.
    pub ipv4: Vec<String>,
    pub ipv6: Vec<String>,
    pub gateway4: String,
    pub gateway6: String,
    pub dns: Vec<String>,
}

impl Device {
    pub fn connected(&self) -> bool {
        self.state.starts_with("connected")
    }

    pub fn has_connection(&self) -> bool {
        !self.connection.is_empty()
    }

    /// The first IPv4 address without its prefix, or an empty string.
    pub fn address4(&self) -> String {
        self.ipv4
            .first()
            .map(|address| address.split('/').next().unwrap_or(address).to_string())
            .unwrap_or_default()
    }
}

/// Which plugin runs a VPN profile.
#[derive(Clone, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum VpnKind {
    WireGuard,
    /// A NetworkManager VPN plugin, by service type such as
    /// `org.freedesktop.NetworkManager.openvpn`.
    Plugin(String),
}

/// One VPN profile.
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Vpn {
    pub name: String,
    pub uuid: String,
    pub kind: VpnKind,
    pub active: bool,
    pub activating: bool,
    /// The tunnel device while it is up.
    pub device: String,
    pub autoconnect: bool,
}

/// The state of every radio and link, read in one pass.
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Overview {
    /// NetworkManager's global state: `connected`, `connecting`, `disconnected`, ...
    pub state: String,
    /// `full`, `limited`, `portal`, `none` or `unknown`.
    pub connectivity: String,
    /// `enabled`, `disabled` or `missing`.
    pub wifi_hw: String,
    pub wifi_on: bool,
    pub wwan_hw: String,
    pub wwan_on: bool,
    /// Every radio is blocked in software (rfkill).
    pub airplane: bool,
    pub devices: Vec<Device>,
    pub vpns: Vec<Vpn>,
}

impl Overview {
    pub fn wifi_present(&self) -> bool {
        self.wifi_hw != "missing"
    }

    /// Wi-Fi hardware exists and is not blocked.
    pub fn wifi_usable(&self) -> bool {
        self.wifi_hw != "missing" && self.wifi_hw != "disabled"
    }

    pub fn wifi_device(&self) -> Option<&Device> {
        self.devices
            .iter()
            .find(|device| device.kind == DeviceKind::Wifi)
    }

    pub fn ethernet_devices(&self) -> impl Iterator<Item = &Device> {
        self.devices
            .iter()
            .filter(|device| device.kind == DeviceKind::Ethernet)
    }

    pub fn modem_device(&self) -> Option<&Device> {
        self.devices
            .iter()
            .find(|device| device.kind == DeviceKind::Modem)
    }

    /// A modem is present when NetworkManager has a modem device or reports
    /// WWAN hardware.
    pub fn modem_present(&self) -> bool {
        self.modem_device().is_some() || self.wwan_hw != "missing"
    }

    /// The device the machine reaches the network through: the connected
    /// device with a default gateway, wired before Wi-Fi before mobile (the
    /// order NetworkManager's default route metrics give them).
    pub fn primary(&self) -> Option<&Device> {
        let rank = |kind: DeviceKind| match kind {
            DeviceKind::Ethernet => 0,
            DeviceKind::Wifi => 1,
            _ => 2,
        };
        self.devices
            .iter()
            .filter(|device| {
                device.connected()
                    && matches!(
                        device.kind,
                        DeviceKind::Ethernet | DeviceKind::Wifi | DeviceKind::Modem
                    )
                    && (!device.gateway4.is_empty() || !device.gateway6.is_empty())
            })
            .min_by_key(|device| rank(device.kind))
    }

    pub fn vpn(&self, name: &str) -> Option<&Vpn> {
        self.vpns.iter().find(|vpn| vpn.name == name)
    }

    /// What the top bar's network icon shows: the best connected link.
    pub fn link(&self) -> Link {
        let mut link = Link::Offline;
        for device in self.devices.iter().filter(|device| device.connected()) {
            match device.kind {
                DeviceKind::Wifi => return Link::Wifi,
                DeviceKind::Ethernet => link = Link::Wired,
                DeviceKind::Tun | DeviceKind::WireGuard if link == Link::Offline => {
                    link = Link::Vpn
                }
                _ if link == Link::Offline => link = Link::Other,
                _ => {}
            }
        }
        link
    }
}

/// The kind of link the bar's network indicator stands for.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Link {
    Offline,
    Wifi,
    Wired,
    Vpn,
    Other,
}

/// A saved connection profile, as the control centre lists them.
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Connection {
    pub uuid: String,
    /// NetworkManager's profile type: `802-11-wireless`, `802-3-ethernet`,
    /// `vpn`, `wireguard`, `tun`, `gsm`, `cdma` or `bluetooth`.
    pub kind: String,
    pub name: String,
    /// The device the profile is active on; empty when it is not active.
    pub device: String,
}

/// How a network protects itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Security {
    Open,
    /// Opportunistic Wireless Encryption: encrypted, with no password.
    Owe,
    Wep,
    /// WPA, or WPA and WPA2 together.
    Wpa,
    Wpa2,
    Wpa3,
    /// A WPA2 and WPA3 transition network: either password works.
    Wpa2Wpa3,
    /// 802.1X: a user name and password, not one shared password.
    Enterprise,
}

impl Security {
    /// From the words NetworkManager prints for an access point (`WPA2
    /// WPA3`, `802.1X`, `--`).
    pub fn parse(raw: &str) -> Self {
        let raw = raw.trim();
        if raw.is_empty() || raw == "--" {
            return Self::Open;
        }
        if raw.contains("802.1X") {
            return Self::Enterprise;
        }
        if raw.contains("OWE") {
            return Self::Owe;
        }
        let wpa3 = raw.contains("WPA3");
        let wpa2 = raw.contains("WPA2");
        let wpa1 = raw.contains("WPA1");
        match (wpa3, wpa2, wpa1) {
            (true, true, _) => Self::Wpa2Wpa3,
            (true, false, _) => Self::Wpa3,
            (false, true, false) => Self::Wpa2,
            (false, true, true) | (false, false, true) => Self::Wpa,
            _ if raw.contains("WEP") => Self::Wep,
            _ => Self::Wpa,
        }
    }

    /// The security a saved profile's `802-11-wireless-security.key-mgmt` stands for.
    pub fn from_key_mgmt(key_mgmt: &str) -> Self {
        match key_mgmt {
            "" => Self::Open,
            "none" | "ieee8021x" => Self::Wep,
            "sae" => Self::Wpa3,
            "owe" => Self::Owe,
            "wpa-eap" | "wpa-eap-suite-b-192" => Self::Enterprise,
            _ => Self::Wpa2,
        }
    }

    /// Whether the network asks for one shared password to join.
    pub fn needs_password(self) -> bool {
        matches!(
            self,
            Self::Wep | Self::Wpa | Self::Wpa2 | Self::Wpa3 | Self::Wpa2Wpa3
        )
    }

    /// Whether the connection is protected at all, for the lock icon.
    pub fn secured(self) -> bool {
        self != Self::Open
    }
}

/// One network in range. Access points that share a name are one network.
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Network {
    pub ssid: String,
    /// 0 to 100.
    pub signal: u8,
    pub security: Security,
    pub in_use: bool,
    /// Whether a saved profile joins this network.
    pub saved: bool,
    /// "2.4 GHz", "5 GHz" or "6 GHz", or empty when unknown.
    pub band: String,
    /// "540 Mbit/s", or empty when the access point does not say.
    pub rate: String,
    pub bssid: String,
}

/// One saved Wi-Fi profile, in range or not.
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Saved {
    /// The profile id, which is its name.
    pub name: String,
    pub uuid: String,
    pub ssid: String,
    pub autoconnect: bool,
    pub priority: i32,
    /// An access point profile: a hotspot, not a network to join.
    pub ap: bool,
    pub active: bool,
    /// `802-11-wireless-security.key-mgmt`; empty for an open network.
    pub key_mgmt: String,
    /// `yes`, `no` or `unknown`.
    pub metered: String,
    /// `bg` (2.4 GHz), `a` (5 GHz) or empty for either.
    pub band: String,
}

impl Saved {
    pub fn security(&self) -> Security {
        Security::from_key_mgmt(&self.key_mgmt)
    }
}

/// The lists the Wi-Fi screens draw from.
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Wifi {
    pub networks: Vec<Network>,
    pub saved: Vec<Saved>,
}

/// What a name stands for: a saved profile, a network in range, or both.
pub struct Resolved<'a> {
    pub profile: Option<&'a Saved>,
    pub network: Option<&'a Network>,
    pub ssid: String,
}

impl Wifi {
    /// Saved profiles that join a network, hotspots left out.
    pub fn joinable(&self) -> impl Iterator<Item = &Saved> {
        self.saved.iter().filter(|saved| !saved.ap)
    }

    /// The hotspot profile that is running, if any.
    pub fn hotspot(&self) -> Option<&Saved> {
        self.saved.iter().find(|saved| saved.ap && saved.active)
    }

    /// The network `key` names: a profile id, else a network name. A network
    /// screen is addressed by name, and a saved profile need not be named
    /// like its network.
    pub fn resolve(&self, key: &str) -> Resolved<'_> {
        let profile = self.joinable().find(|saved| saved.name == key).or_else(|| {
            self.joinable()
                .filter(|saved| saved.ssid == key)
                .max_by_key(|saved| saved.active)
        });
        let ssid = profile.map_or_else(|| key.to_string(), |saved| saved.ssid.clone());
        let network = self.networks.iter().find(|network| network.ssid == ssid);
        Resolved {
            profile,
            network,
            ssid,
        }
    }

    /// The joined network and the profile that joined it.
    pub fn current(&self) -> Option<(Option<&Network>, Option<&Saved>)> {
        let profile = self.joinable().find(|saved| saved.active);
        let network = self.networks.iter().find(|network| network.in_use);
        match (network, profile) {
            (None, None) => None,
            (Some(network), None) => Some((
                Some(network),
                self.joinable().find(|saved| saved.ssid == network.ssid),
            )),
            (network, profile) => Some((network, profile)),
        }
    }
}

/// "2.4 GHz", "5 GHz" or "6 GHz" from a frequency in MHz. Empty when the
/// frequency is zero or in no known band.
pub fn band_label(mhz: u32) -> String {
    match mhz {
        2400..=2499 => "2.4 GHz",
        4900..=5899 => "5 GHz",
        5925..=7125 => "6 GHz",
        _ => "",
    }
    .to_string()
}

/// Filled bars for a row, 0 to 4, from the signal percentage.
pub fn signal_level(signal: u8) -> u8 {
    match signal {
        80..=u8::MAX => 4,
        60..=79 => 3,
        40..=59 => 2,
        1..=39 => 1,
        0 => 0,
    }
}

/// How a hidden network protects itself, as the hidden-network form offers it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HiddenSecurity {
    Open,
    Wpa2,
    Wpa3,
}

impl HiddenSecurity {
    pub(crate) fn key_mgmt(self) -> Option<&'static str> {
        match self {
            Self::Open => None,
            Self::Wpa2 => Some("wpa-psk"),
            Self::Wpa3 => Some("sae"),
        }
    }
}
