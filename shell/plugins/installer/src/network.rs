//! The Network page's data (`InstallerNetworkPage.qml`): the wired state and the Wi-Fi networks `nmcli` lists, and joining one.
//! The page runs the plain `nmcli` (not the daemon): `nmcli --terse --fields DEVICE,TYPE,STATE device` for the wired line and
//! `nmcli --terse --escape no --fields IN-USE,SIGNAL,SECURITY,SSID device wifi list --rescan auto` for the list.

/// One Wi-Fi network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wifi {
    pub ssid: String,
    pub connected: bool,
    pub signal: u32,
    pub secured: bool,
}

impl Wifi {
    /// `Connected · Secured · 80%`: the state, the security and the signal.
    pub fn detail(&self) -> String {
        format!(
            "{} \u{b7} {} \u{b7} {}%",
            if self.connected {
                "Connected"
            } else {
                "Available"
            },
            if self.secured { "Secured" } else { "Open" },
            self.signal
        )
    }
}

/// What the two scans printed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scanned {
    /// The output of the device list, when it ran.
    pub devices: Option<String>,
    /// The output of the Wi-Fi list, or none when `nmcli` failed.
    pub wifi: Option<String>,
    /// Why the scan could not run at all (the worker thread did not start), when that is so.
    pub error: Option<String>,
}

/// The page's state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Network {
    /// `Wired: connected`, or empty without an ethernet device.
    pub wired: String,
    /// What the page tells about the last scan or join.
    pub status: String,
    pub networks: Vec<Wifi>,
    pub selected: String,
    pub password: String,
    pub busy: bool,
    /// The status reports a failure: drawn red.
    pub status_error: bool,
}

/// The wired line from `nmcli device`: the first ethernet device, connected or not.
pub fn parse_wired(text: &str) -> String {
    for line in text.trim().lines() {
        let fields: Vec<&str> = line.split(':').collect();
        if fields.len() >= 3 && fields[1] == "ethernet" {
            let state = if fields[2] == "connected" {
                "connected"
            } else {
                "not connected"
            };
            return format!("Wired: {state}");
        }
    }
    String::new()
}

/// The networks of `nmcli device wifi list`: one for each name (the strongest, or the one in use), the connected first and then by
/// signal, at most six.
pub fn parse_wifi(text: &str) -> Vec<Wifi> {
    let mut best: Vec<Wifi> = Vec::new();
    for line in text.trim().lines() {
        let fields: Vec<&str> = line.split(':').collect();
        if fields.len() < 4 {
            continue;
        }
        let ssid = fields[3..].join(":");
        if ssid.is_empty() {
            continue;
        }
        let network = Wifi {
            ssid: ssid.clone(),
            connected: fields[0] == "*",
            signal: fields[1].trim().parse().unwrap_or(0),
            secured: !fields[2].is_empty() && fields[2] != "--",
        };
        match best.iter_mut().find(|known| known.ssid == ssid) {
            Some(known) => {
                if network.signal > known.signal || network.connected {
                    *known = network;
                }
            }
            None => best.push(network),
        }
    }
    best.sort_by(|a, b| b.connected.cmp(&a.connected).then(b.signal.cmp(&a.signal)));
    best.truncate(6);
    best
}

impl Network {
    pub fn selected_network(&self) -> Option<&Wifi> {
        self.networks
            .iter()
            .find(|network| network.ssid == self.selected)
    }

    /// A secured network that is not joined asks for a password.
    pub fn needs_password(&self) -> bool {
        self.selected_network()
            .is_some_and(|network| network.secured && !network.connected)
    }

    pub fn can_join(&self) -> bool {
        self.selected_network()
            .is_some_and(|network| !network.connected)
            && !self.busy
            && (!self.needs_password() || self.password.chars().count() >= 8)
    }

    pub fn select(&mut self, ssid: String) {
        self.selected = ssid;
        self.password.clear();
        self.status.clear();
        self.status_error = false;
    }

    /// Takes what a scan printed. A failed Wi-Fi list says so, as the QML's status does until the person selects a network.
    pub fn scanned(&mut self, scanned: Scanned) {
        if let Some(devices) = scanned.devices {
            self.wired = parse_wired(&devices);
        }
        if let Some(error) = scanned.error {
            self.status = format!("Could not look for networks: {error}");
            self.status_error = true;
            return;
        }
        match scanned.wifi {
            Some(text) => {
                self.networks = parse_wifi(&text);
            }
            None => {
                self.status = NO_WIFI.to_owned();
                self.status_error = true;
            }
        }
    }

    /// Joining starts: what to join, with the password when one is asked for.
    pub fn begin_join(&mut self) -> Option<(String, Option<String>)> {
        if !self.can_join() {
            return None;
        }
        self.busy = true;
        self.status = format!("Joining {}\u{2026}", self.selected);
        self.status_error = false;
        let password = self.needs_password().then(|| self.password.clone());
        Some((self.selected.clone(), password))
    }

    /// A join ended. `error` is why the program could not run at all, which the page says instead of the password hint.
    pub fn joined(&mut self, ok: bool, error: Option<String>) {
        self.busy = false;
        self.password.clear();
        self.status_error = !ok;
        self.status = if let Some(error) = error {
            format!("Could not join {}: {error}", self.selected)
        } else if ok {
            format!("Connected to {}.", self.selected)
        } else {
            format!(
                "Could not join {}. Check the password and try again.",
                self.selected
            )
        };
    }
}

/// The status of a Wi-Fi list that failed.
pub const NO_WIFI: &str = "Wi-Fi is not available on this computer.";

#[cfg(test)]
mod tests {
    use super::*;

    const WIFI: &str = " :72:WPA2:CoffeeShop\n*:88:WPA2:HomeNet\n :40:WPA2:HomeNet\n :55::OpenAir\n :30:WPA2:\n :20:--:Colon:Name\n";

    #[test]
    fn the_list_has_one_entry_for_each_name_connected_first_then_by_signal() {
        let networks = parse_wifi(WIFI);
        let names: Vec<_> = networks.iter().map(|n| n.ssid.as_str()).collect();
        assert_eq!(names, ["HomeNet", "CoffeeShop", "OpenAir", "Colon:Name"]);
        assert!(networks[0].connected && networks[0].signal == 88);
        assert!(!networks[2].secured);
        assert!(!networks[3].secured, "`--` is no security");
    }

    #[test]
    fn at_most_six_networks_are_listed() {
        let text: String = (0..9).map(|n| format!(" :{n}0:WPA2:net{n}\n")).collect();
        assert_eq!(parse_wifi(&text).len(), 6);
    }

    #[test]
    fn a_detail_line_names_the_state_the_security_and_the_signal() {
        let networks = parse_wifi(WIFI);
        assert_eq!(networks[0].detail(), "Connected \u{b7} Secured \u{b7} 88%");
        assert_eq!(networks[2].detail(), "Available \u{b7} Open \u{b7} 55%");
    }

    #[test]
    fn the_wired_line_is_the_first_ethernet_device() {
        assert_eq!(
            parse_wired("lo:loopback:unmanaged\neth0:ethernet:connected\n"),
            "Wired: connected"
        );
        assert_eq!(
            parse_wired("eth0:ethernet:unavailable\n"),
            "Wired: not connected"
        );
        assert_eq!(parse_wired("wlan0:wifi:connected\n"), "");
    }

    #[test]
    fn joining_a_secured_network_needs_eight_characters() {
        let mut network = Network::default();
        network.scanned(Scanned {
            devices: None,
            wifi: Some(WIFI.to_owned()),
            error: None,
        });
        network.select("CoffeeShop".to_owned());
        assert!(network.needs_password() && !network.can_join());
        network.password = "12345678".to_owned();
        assert!(network.can_join());
        assert_eq!(
            network.begin_join(),
            Some(("CoffeeShop".to_owned(), Some("12345678".to_owned())))
        );
        assert!(network.busy && network.status == "Joining CoffeeShop\u{2026}");
        assert!(!network.can_join(), "busy");
        network.joined(false, None);
        assert!(network.status_error);
        network.select("OpenAir".to_owned());
        assert_eq!(network.begin_join(), Some(("OpenAir".to_owned(), None)));
        network.select("HomeNet".to_owned());
        assert!(!network.can_join(), "already connected");
    }

    #[test]
    fn a_failed_list_says_wifi_is_not_available() {
        let mut network = Network::default();
        network.scanned(Scanned {
            devices: Some(String::new()),
            wifi: None,
            error: None,
        });
        assert_eq!(network.status, NO_WIFI);
        assert!(network.status_error);
        network.select("x".to_owned());
        assert_eq!(network.status, "", "selecting a network clears the status");
    }

    #[test]
    fn a_scan_or_join_that_could_not_start_says_why_on_the_page() {
        let mut network = Network::default();
        network.scanned(Scanned {
            devices: None,
            wifi: None,
            error: Some("Resource temporarily unavailable".to_owned()),
        });
        assert_eq!(
            network.status,
            "Could not look for networks: Resource temporarily unavailable"
        );
        assert!(network.status_error);
        network.selected = "HomeNet".to_owned();
        network.joined(false, Some("Resource temporarily unavailable".to_owned()));
        assert_eq!(
            network.status,
            "Could not join HomeNet: Resource temporarily unavailable"
        );
        assert!(network.status_error && !network.busy);
    }
}
