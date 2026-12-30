//! The reads and writes that block: NetworkManager, BlueZ, the VPN programs, power profiles, GSettings and the public address.
//!
//! `bingux-system` calls wait for a daemon or a program, so each runs on a [`Worker`] of its own (the plugin thread is the
//! compositor's, and shared with every other plugin) and answers with a [`Change`]: a closure that writes what it found into the
//! [`Data`]. The answer is posted to the plugin thread, which runs it there, so no write to the model ever happens anywhere else.
//! The workers end with the plugin's generation ([`Tx::shutdown`]).

use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bingux_shell_host::{Stop, Worker};
use bingux_system::bluetooth::Bluetooth as BlueZ;
use bingux_system::display::{Displays, GsettingsCli, NightLight};
use bingux_system::network::{Link as SystemLink, NetworkManager, Security};
use bingux_system::power::Power;
use bingux_system::vpn::{Provider, Status, Vpns};
use gnoblin::Poster;

use crate::model::{
    Bluetooth, BtDevice, Connection, Data, Link, Night, Node, PowerModes, Public, Radio, Vpn, Wifi,
};
use crate::plugin::Plugin;

/// A write to the data, made on the plugin's thread.
pub type Change = Box<dyn FnOnce(&mut Data) + Send>;

/// Something a worker hands to the plugin thread, which runs it there with the plugin.
type Posted = Box<dyn FnOnce(&Plugin) + Send>;

struct Shared {
    /// What the workers answered since the plugin thread last looked.
    mailbox: Mutex<Vec<Posted>>,
    /// How the plugin thread is told that there is mail; `None` where nothing runs it (a test calls [`Plugin::deliver`]).
    poster: Option<Poster>,
    /// Whether a delivery is already on its way to the plugin thread.
    asked: AtomicBool,
    workers: Mutex<Vec<Worker>>,
    closed: AtomicBool,
}

/// The way to start a worker and the way a worker answers: one handle the plugin and its workers all hold.
#[derive(Clone)]
pub struct Tx {
    shared: Arc<Shared>,
}

impl Tx {
    /// A handle whose answers wake the plugin thread through `poster`.
    pub fn new(poster: Option<Poster>) -> Self {
        Self {
            shared: Arc::new(Shared {
                mailbox: Mutex::default(),
                poster,
                asked: AtomicBool::new(false),
                workers: Mutex::default(),
                closed: AtomicBool::new(false),
            }),
        }
    }

    /// Hands `what` to the plugin thread.
    pub fn post(&self, what: impl FnOnce(&Plugin) + Send + 'static) {
        self.shared
            .mailbox
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Box::new(what));
        if let Some(poster) = &self.shared.poster
            && !self.shared.asked.swap(true, Ordering::AcqRel)
        {
            let _ = poster.post(|_| {
                if let Some(plugin) = crate::plugin::active() {
                    plugin.deliver();
                }
            });
        }
    }

    /// What was posted since the last call, in order.
    pub fn take(&self) -> Vec<Posted> {
        self.shared.asked.store(false, Ordering::Release);
        std::mem::take(
            &mut *self
                .shared
                .mailbox
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        )
    }

    /// Starts `body` on a worker named `name`; it ends with the plugin. The stop flag is the one the body looks at: setting it
    /// asks the body to end. `None` when the plugin is ending or the thread could not be started.
    pub fn start(
        &self,
        name: &str,
        body: impl FnOnce(&Stop, &Tx) + Send + 'static,
    ) -> Option<Arc<Stop>> {
        self.start_waking(name, || {}, body)
    }

    /// [`start`](Self::start) for a body that blocks in something the stop flag cannot end (a program's output): `wake` runs when
    /// the worker is dropped, after the flag is set, and ends what the body is blocked in. It must not block.
    pub fn start_waking(
        &self,
        name: &str,
        wake: impl FnOnce() + Send + 'static,
        body: impl FnOnce(&Stop, &Tx) + Send + 'static,
    ) -> Option<Arc<Stop>> {
        if self.shared.closed.load(Ordering::Acquire) {
            return None;
        }
        let tx = self.clone();
        let worker = Worker::spawn(name, wake, move |stop| body(stop, &tx)).ok()?;
        let stop = Arc::clone(worker.stop());
        let mut workers = self
            .shared
            .workers
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // A worker that has ended is joined (at once) and forgotten.
        workers.retain(|worker| !worker.is_finished());
        workers.push(worker);
        Some(stop)
    }

    /// The plugin's generation retires: every worker is asked to stop, then joined (each for at most the host's wait).
    pub fn shutdown(&self) {
        self.shared.closed.store(true, Ordering::Release);
        let workers = std::mem::take(
            &mut *self
                .shared
                .workers
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        for worker in &workers {
            worker.stop().set();
        }
        drop(workers);
    }
}

/// Runs `job` on a worker of its own, giving it the way to answer.
pub fn spawn(tx: &Tx, job: impl FnOnce(&Tx) + Send + 'static) {
    let _ = tx.start("bingux-cc-job", move |_, tx| job(tx));
}

fn send(tx: &Tx, change: impl FnOnce(&mut Data) + Send + 'static) {
    tx.post(move |plugin| plugin.apply(Box::new(change)));
}

/// How long a connection change waits (`nmcli --wait 10`).
const CONNECT_WAIT: Duration = Duration::from_secs(10);

fn security_word(security: Security) -> &'static str {
    match security {
        Security::Open => "Open",
        Security::Owe => "OWE",
        Security::Wep => "WEP",
        Security::Wpa => "WPA",
        Security::Wpa2 => "WPA2",
        Security::Wpa3 => "WPA3",
        Security::Wpa2Wpa3 => "WPA2 WPA3",
        Security::Enterprise => "802.1X",
    }
}

/// The bar's link (`SystemIndicators.updateNetworkState`) for NetworkManager's.
pub fn link_of(link: SystemLink) -> Link {
    match link {
        SystemLink::Offline => Link::Offline,
        SystemLink::Wifi => Link::Wifi,
        SystemLink::Wired => Link::Wired,
        SystemLink::Vpn => Link::Vpn,
        SystemLink::Other => Link::Other,
    }
}

/// Reads the link every few seconds for the tile (`SystemIndicators.qml:171-197`).
pub fn read_link(tx: &Tx) {
    spawn(tx, |tx| {
        let link = link_now();
        send(tx, move |data| data.link = link);
    });
}

fn link_now() -> Link {
    NetworkManager::system()
        .and_then(|nm| nm.overview())
        .map_or(Link::Unknown, |overview| link_of(overview.link()))
}

/// How long the tile's link goes without a read when NetworkManager said nothing: the signals are how a change is heard, and
/// this is for a NetworkManager that came onto the bus after the watch was made.
const LINK_SLOW: Duration = Duration::from_secs(60);

/// Keeps the tile's link (`SystemIndicators.updateNetworkState`) up to date whether the card is open or not: a worker reads it,
/// then sleeps until NetworkManager says the state of the link changed. It used to start a thread, and a connection to the system
/// bus, every five seconds.
pub fn follow_link(tx: &Tx) {
    let _ = tx.start("bingux-cc-link", |stop, tx| {
        let watch = bingux_system::Bus::system()
            .ok()
            .and_then(|bus| bus.watch(&NetworkManager::link_signals()).ok());
        let mut last = None;
        while !stop.is_set() {
            let link = link_now();
            if last != Some(link) {
                last = Some(link);
                send(tx, move |data| data.link = link);
            }
            match &watch {
                Some(watch) => {
                    watch.wait(LINK_SLOW);
                }
                None => {
                    if stop.sleep(LINK_SLOW) {
                        return;
                    }
                }
            }
        }
    });
}

/// Reads the connections, the Wi-Fi radio and the networks in range (`refreshNetwork`).
pub fn read_network(tx: &Tx) {
    spawn(tx, |tx| {
        let nm = match NetworkManager::system() {
            Ok(nm) => nm,
            Err(_) => {
                send(tx, |data| {
                    data.net.loading_connections = false;
                    data.net.scanning = false;
                    data.net.radio = Radio::Unknown;
                    data.net.error =
                        "Could not load connections. Open Network settings to manage them."
                            .to_owned();
                });
                return;
            }
        };
        let connections = nm.connections();
        let overview = nm.overview();
        let radio = match &overview {
            Ok(overview) if overview.wifi_on => Radio::Enabled,
            Ok(_) => Radio::Disabled,
            Err(_) => Radio::Unknown,
        };
        let wifi = if radio == Radio::Disabled {
            Ok(Vec::new())
        } else {
            nm.wifi().map(|wifi| {
                let mut seen = std::collections::HashSet::new();
                let mut rows: Vec<Wifi> = wifi
                    .networks
                    .iter()
                    .filter(|network| !network.ssid.is_empty() && seen.insert(network.ssid.clone()))
                    .map(|network| Wifi {
                        name: network.ssid.clone(),
                        connected: network.in_use,
                        signal: network.signal,
                        security: security_word(network.security).to_owned(),
                    })
                    .collect();
                rows.sort_by(|a, b| b.connected.cmp(&a.connected).then(b.signal.cmp(&a.signal)));
                rows
            })
        };
        let link = overview
            .as_ref()
            .map(|overview| link_of(overview.link()))
            .ok();
        send(tx, move |data| {
            data.net.loading_connections = false;
            data.net.scanning = false;
            data.net.radio_busy = false;
            data.net.radio = radio;
            if radio == Radio::Unknown {
                data.net.error = "Could not read the Wi-Fi radio state.".to_owned();
            }
            match connections {
                Ok(list) => {
                    let mut rows: Vec<Connection> = list
                        .into_iter()
                        .map(|connection| Connection {
                            connected: !connection.device.is_empty(),
                            uuid: connection.uuid,
                            kind: connection.kind,
                            name: connection.name,
                        })
                        .collect();
                    rows.sort_by(|a, b| {
                        b.connected
                            .cmp(&a.connected)
                            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                    });
                    data.net.connections = rows;
                    if data.net.error.starts_with("Could not load") {
                        data.net.error.clear();
                    }
                }
                Err(_) => {
                    data.net.error =
                        "Could not load connections. Open Network settings to manage them."
                            .to_owned();
                }
            }
            if let Ok(rows) = wifi {
                data.net.wifi = rows;
            }
            if let Some(link) = link {
                data.link = link;
            }
        });
    });
}

/// Switches the Wi-Fi radio (`nmcli radio wifi on|off`).
pub fn set_wifi(tx: &Tx, on: bool) {
    spawn(tx, move |tx| {
        let result = NetworkManager::system().and_then(|nm| nm.set_wifi_enabled(on));
        send(tx, move |data| {
            data.net.radio_busy = false;
            match result {
                Ok(()) => {
                    data.net.radio = if on { Radio::Enabled } else { Radio::Disabled };
                    data.net.error.clear();
                }
                Err(_) => {
                    data.net.error = if on {
                        "Could not enable Wi-Fi. Check Network settings."
                    } else {
                        "Could not disable Wi-Fi."
                    }
                    .to_owned();
                }
            }
        });
        read_network(tx);
    });
}

/// Brings a saved connection up or down and reads the network again.
pub fn change_connection(tx: &Tx, uuid: String, up: bool) {
    spawn(tx, move |tx| {
        let result = NetworkManager::system().and_then(|nm| {
            if up {
                nm.up_by_uuid(&uuid, CONNECT_WAIT)
            } else {
                nm.disconnect(&uuid)
            }
        });
        send(tx, move |data| {
            data.net.pending = None;
            data.net.error = if result.is_ok() {
                String::new()
            } else {
                "Could not change this connection. Open Network settings to check it.".to_owned()
            };
        });
        read_network(tx);
    });
}

/// What reads BlueZ: the system's, or a stand-in in a test.
pub type BluetoothRead =
    Arc<dyn Fn() -> bingux_system::Result<bingux_system::bluetooth::State> + Send + Sync>;

/// The reader of the system's BlueZ.
pub fn system_bluetooth() -> BluetoothRead {
    Arc::new(|| BlueZ::system().and_then(|bluez| bluez.state()))
}

/// Reads Bluetooth. `keep_busy` keeps the mark of a device a write is still working on (a periodic read must not clear it; the
/// read that ends a write does).
pub fn read_bluetooth(tx: &Tx, read: BluetoothRead, keep_busy: bool) {
    spawn(tx, move |tx| {
        let state = read();
        send(tx, move |data| {
            let busy: Vec<_> = data
                .bluetooth
                .devices
                .iter()
                .filter_map(|device| Some((device.mac.clone(), device.busy?)))
                .collect();
            data.bluetooth = match state {
                Ok(state) => Bluetooth {
                    adapter: state.adapter.is_some(),
                    powered: state
                        .adapter
                        .as_ref()
                        .is_some_and(|adapter| adapter.powered),
                    discovering: state
                        .adapter
                        .as_ref()
                        .is_some_and(|adapter| adapter.discovering),
                    devices: state
                        .devices
                        .into_iter()
                        .map(|device| BtDevice {
                            busy: keep_busy
                                .then(|| {
                                    busy.iter()
                                        .find(|(mac, _)| *mac == device.mac)
                                        .map(|(_, busy)| *busy)
                                })
                                .flatten(),
                            mac: device.mac,
                            name: device.name,
                            icon: device.icon,
                            paired: device.paired,
                            connected: device.connected,
                        })
                        .collect(),
                },
                Err(_) => Bluetooth::default(),
            };
        });
    });
}

/// Runs a Bluetooth write, then reads the state again.
pub fn bluetooth_write(
    tx: &Tx,
    job: impl FnOnce(&BlueZ) -> bingux_system::Result<()> + Send + 'static,
) {
    spawn(tx, move |tx| {
        if let Ok(bluez) = BlueZ::system() {
            let _ = job(&bluez);
        }
        read_bluetooth(tx, system_bluetooth(), false);
    });
}

/// The words after a VPN's name (`control-centre-services.py` `status`).
pub fn vpn_subtitle(row: &Provider) -> String {
    if !row.can_toggle && row.status == Status::Unavailable {
        return "Service unavailable".to_owned();
    }
    let word = match (row.id.as_str(), row.status) {
        ("tailscale", Status::Connected) => "Private network connected",
        ("tailscale", Status::NeedsLogin) => "Sign in required",
        ("tailscale", Status::ExitNodeActive) => "Exit node active",
        ("tailscale", Status::ExitNodeOffline) => "Exit node unavailable",
        (_, Status::Connected) => {
            return if row.country.is_empty() {
                "Connected".to_owned()
            } else {
                format!("Connected - {}", row.country)
            };
        }
        (_, Status::Connecting) => "Connecting",
        (_, Status::Disconnecting) => "Disconnecting",
        (_, Status::Disconnected) => "Disconnected",
        (_, Status::Blocked) => "Disconnected - traffic blocked",
        (_, Status::Error) => "Connection error",
        (_, Status::NeedsLogin) => "Sign in required",
        (_, Status::ExitNodeActive) => "Exit node active",
        (_, Status::ExitNodeOffline) => "Exit node unavailable",
        (_, Status::Unavailable) => "Unavailable",
    };
    word.to_owned()
}

/// Reads the picture AccountsService keeps for the signed-in account (`ControlCentreOverview.qml:21`): a file that is a PNG or a
/// JPEG, as the QML's `Image` is ready only for a picture it can decode.
pub fn read_account(tx: &Tx) {
    spawn(tx, |tx| {
        let picture = std::env::var("USER")
            .ok()
            .filter(|user| !user.is_empty() && !user.contains('/'))
            .map(|user| std::path::PathBuf::from("/var/lib/AccountsService/icons").join(user))
            .filter(|path| is_picture(path));
        send(tx, move |data| data.account_image = picture);
    });
}

/// Whether `path` starts like a PNG or a JPEG.
pub fn is_picture(path: &std::path::Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 4];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut head))
        .is_ok()
        && (head == [0x89, b'P', b'N', b'G'] || head[..2] == [0xff, 0xd8])
}

/// A Tailscale node as the page lists it.
fn node(node: &bingux_system::vpn::Node) -> Node {
    Node {
        id: node.id.clone(),
        name: node.name.clone(),
        dns: node.dns.clone(),
        ips: node.ips.clone(),
        os: node.os.clone(),
        online: node.online,
        is_self: node.is_self,
        exit_option: node.exit_option,
        provider: node.provider.clone(),
        country: node.country.clone(),
        country_code: node.country_code.clone(),
        city: node.city.clone(),
    }
}

/// Reads the optional tiles' state: VPNs, Do Not Disturb, Night Light and the power modes (the services worker's `refresh`).
pub fn read_controls(tx: &Tx) {
    spawn(tx, |tx| {
        let vpns: Vec<Vpn> = Vpns::new(NetworkManager::system().ok())
            .rows()
            .iter()
            .map(|row| Vpn {
                id: row.id.clone(),
                name: row.name.clone(),
                subtitle: vpn_subtitle(row),
                connected: row.connected,
                can_toggle: row.can_toggle,
                nodes: row.nodes.iter().map(node).collect(),
                exit_node: row.exit_node.clone(),
                preferences: row.preferences.clone(),
            })
            .collect();
        let dnd = dnd_read();
        let night = night_read();
        let power = Power::system().and_then(|power| power.profiles()).ok();
        send(tx, move |data| {
            data.vpns = vpns;
            data.dnd_available = dnd.is_some();
            data.dnd = dnd.unwrap_or(false);
            data.night = night;
            data.power = power.map_or_else(PowerModes::default, |profiles| PowerModes {
                available: !profiles.choices.is_empty(),
                profile: profiles.active,
                profiles: profiles.choices,
            });
            data.ready = true;
            data.error.clear();
        });
    });
}

const NOTIFICATIONS: &str = "org.gnome.desktop.notifications";

use bingux_system::display::Gsettings;

/// Do Not Disturb is `show-banners` turned round; `None` when the setting cannot be read.
fn dnd_read() -> Option<bool> {
    GsettingsCli
        .get(NOTIFICATIONS, "show-banners")
        .ok()
        .map(|value| value.trim() != "true")
}

fn night_read() -> Night {
    match NightLight::new(&GsettingsCli).read() {
        Ok(night) => Night {
            available: true,
            enabled: night.enabled,
            active: night.enabled
                && Displays::session().is_ok_and(|displays| displays.night_light_active()),
        },
        Err(_) => Night::default(),
    }
}

/// Writes the Do Not Disturb setting.
pub fn set_dnd(tx: &Tx, on: bool) {
    spawn(tx, move |tx| {
        let result = GsettingsCli.set(
            NOTIFICATIONS,
            "show-banners",
            if on { "false" } else { "true" },
        );
        done(tx, result.is_ok());
    });
}

/// Writes the Night Light setting.
pub fn set_night_light(tx: &Tx, on: bool) {
    spawn(tx, move |tx| {
        let result = NightLight::new(&GsettingsCli).set_enabled(on);
        done(tx, result.is_ok());
    });
}

/// Switches the power mode.
pub fn set_profile(tx: &Tx, name: String) {
    spawn(tx, move |tx| {
        let result = Power::system().and_then(|power| power.set_profile(&name));
        done(tx, result.is_ok());
    });
}

/// Connects or disconnects a VPN row.
pub fn set_vpn(tx: &Tx, id: String, on: bool) {
    spawn(tx, move |tx| {
        let result = Vpns::new(NetworkManager::system().ok()).set_connected(&id, on);
        done(tx, result.is_ok());
    });
}

/// Chooses Tailscale's exit node by the node's id; an empty id stops using one (`kind: "tailscale"`, `setting: "exit-node"`).
pub fn set_tailscale_exit(tx: &Tx, id: String) {
    spawn(tx, move |tx| {
        let result = Vpns::new(NetworkManager::system().ok()).set_tailscale_exit_node(&id);
        done_with(tx, result);
    });
}

/// Turns one of Tailscale's flags on or off (`accept-dns`, `accept-routes`, `shields-up`, `exit-node-allow-lan-access`).
pub fn set_tailscale_flag(tx: &Tx, flag: String, on: bool) {
    spawn(tx, move |tx| {
        let result = Vpns::new(NetworkManager::system().ok()).set_tailscale_flag(&flag, on);
        done_with(tx, result);
    });
}

/// What the page says of a failed Tailscale change: the sentences `control-centre-services.py` raises as its own, and for any
/// other failure of the program the one sentence it gives for a program that did not succeed.
pub fn tailscale_error(error: &bingux_system::Error) -> String {
    use bingux_system::ErrorKind;
    match error.kind {
        ErrorKind::NotFound | ErrorKind::Invalid => error.message.clone(),
        _ if error.message.starts_with("Tailscale must be signed in") => error.message.clone(),
        _ => "The service could not complete the request. Check its settings or permissions."
            .to_owned(),
    }
}

/// [`done`], with the reason of a failed Tailscale change.
fn done_with(tx: &Tx, result: bingux_system::Result<()>) {
    let error = result.err().map(|error| tailscale_error(&error));
    send(tx, move |data| {
        data.busy = false;
        data.error = error.unwrap_or_default();
    });
    read_controls(tx);
}

/// An action ended: the busy flag clears, a failure is said, and the controls are read again.
fn done(tx: &Tx, ok: bool) {
    send(tx, move |data| {
        data.busy = false;
        data.error = if ok {
            String::new()
        } else {
            "The service could not complete this change.".to_owned()
        };
    });
    read_controls(tx);
}

/// Whether Keep Awake can work: one of the inhibit programs is on the path.
pub fn awake_available() -> bool {
    on_path("gnome-session-inhibit") || on_path("systemd-inhibit")
}

fn on_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(program).is_file()))
}

/// The command that holds the inhibition while Keep Awake is on (`ControlCentreServices.qml:173-183`).
pub fn inhibit_command() -> Option<Command> {
    if let Some(custom) = std::env::var("BINGUX_SESSION_INHIBIT")
        .ok()
        .filter(|program| !program.is_empty())
    {
        let mut command = Command::new(custom);
        command.args([
            "--inhibit",
            "idle:suspend",
            "--reason",
            "Keep Awake from Control Centre",
            "sleep",
            "infinity",
        ]);
        return Some(command);
    }
    if on_path("gnome-session-inhibit") {
        let mut command = Command::new("gnome-session-inhibit");
        command.args([
            "--inhibit",
            "idle:suspend",
            "--reason",
            "Keep Awake from Control Centre",
            "sleep",
            "infinity",
        ]);
        return Some(command);
    }
    if on_path("systemd-inhibit") {
        let mut command = Command::new("systemd-inhibit");
        command.args([
            "--what=idle:sleep",
            "--who=Bingux",
            "--why=Keep awake",
            "--mode=block",
            "sleep",
            "infinity",
        ]);
        return Some(command);
    }
    None
}

/// The public address, when `privacy.public_ip_lookup` allows it (`control-centre-services.py` `public_network`).
pub fn read_public(tx: &Tx) {
    spawn(tx, |tx| {
        let allowed =
            bingux_config::load().is_ok_and(|loaded| loaded.config.privacy.public_ip_lookup);
        if !allowed {
            send(tx, |data| data.public = Public::Idle);
            return;
        }
        let output = Command::new("curl")
            .args([
                "--silent",
                "--show-error",
                "--max-time",
                "8",
                "https://ipapi.co/json/",
            ])
            .stdin(Stdio::null())
            .output();
        let public = match output {
            Ok(output) if output.status.success() => {
                match serde_json::from_slice::<serde_json::Value>(&output.stdout) {
                    Ok(value) => {
                        let text = |key: &str| {
                            value
                                .get(key)
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or_default()
                                .to_owned()
                        };
                        Public::Ready {
                            ip: text("ip"),
                            provider: text("org"),
                            country: text("country_name"),
                            region: text("region"),
                        }
                    }
                    Err(_) => Public::Error(String::new()),
                }
            }
            _ => Public::Error(String::new()),
        };
        send(tx, move |data| data.public = public);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn row(id: &str, status: Status, country: &str, can_toggle: bool) -> Provider {
        Provider {
            id: id.to_owned(),
            name: id.to_owned(),
            connected: status == Status::Connected,
            status,
            country: country.to_owned(),
            can_toggle,
            nodes: Vec::new(),
            exit_node: String::new(),
            preferences: BTreeMap::new(),
        }
    }

    #[test]
    fn a_vpn_says_where_it_stands() {
        assert_eq!(
            vpn_subtitle(&row("mullvad", Status::Connected, "Sweden", true)),
            "Connected - Sweden"
        );
        assert_eq!(
            vpn_subtitle(&row("mullvad", Status::Blocked, "", true)),
            "Disconnected - traffic blocked"
        );
        assert_eq!(
            vpn_subtitle(&row("tailscale", Status::Connected, "", true)),
            "Private network connected"
        );
        assert_eq!(
            vpn_subtitle(&row("tailscale", Status::NeedsLogin, "", true)),
            "Sign in required"
        );
        assert_eq!(
            vpn_subtitle(&row("nm:1", Status::Disconnected, "", true)),
            "Disconnected"
        );
        assert_eq!(
            vpn_subtitle(&row("tailscale", Status::Unavailable, "", false)),
            "Service unavailable"
        );
    }

    #[test]
    fn what_a_worker_posts_waits_in_the_mailbox_until_it_is_taken() {
        let tx = Tx::new(None);
        send(&tx, |data| data.busy = true);
        send(&tx, |data| data.error = "x".to_owned());
        assert_eq!(tx.take().len(), 2);
        assert!(tx.take().is_empty());
    }
}
