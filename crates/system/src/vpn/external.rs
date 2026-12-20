//! VPN providers that have a program of their own, read the way the control
//! centre reads them: `mullvad status --json` and `tailscale status --json`,
//! next to the NetworkManager VPN profiles.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::network::{NetworkManager, Vpn};
use crate::{Error, ErrorKind, Result};

const READ: Duration = Duration::from_secs(3);
const ACT: Duration = Duration::from_secs(12);

/// Running the providers' programs. The default runs the real ones; a test
/// hands in a fake.
pub trait Programs {
    /// Whether `program` is installed.
    fn exists(&self, program: &str) -> bool;
    /// Run it and return trimmed stdout. A non-zero exit is an error.
    fn run(&self, program: &str, args: &[&str], timeout: Duration) -> Result<String>;
}

/// The programs on `PATH`.
pub struct PathPrograms;

impl Programs for PathPrograms {
    fn exists(&self, program: &str) -> bool {
        std::env::var_os("PATH")
            .map(|path| std::env::split_paths(&path).any(|dir| dir.join(program).is_file()))
            .unwrap_or(false)
    }

    fn run(&self, program: &str, args: &[&str], timeout: Duration) -> Result<String> {
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let start = Instant::now();
        let mut stdout = child.stdout.take();
        let reader = std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(pipe) = stdout.as_mut() {
                let _ = std::io::Read::read_to_string(pipe, &mut text);
            }
            text
        });
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if start.elapsed() >= timeout {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Error::new(
                    ErrorKind::Timeout,
                    format!("{program} timed out"),
                ));
            }
            std::thread::sleep(Duration::from_millis(15));
        };
        let text = reader.join().unwrap_or_default();
        if status.success() {
            Ok(text.trim().to_string())
        } else {
            Err(Error::failed(format!(
                "The service could not complete the request: {program} exited with {status}"
            )))
        }
    }
}

/// Where a provider's connection stands.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Status {
    Connected,
    Connecting,
    Disconnecting,
    Disconnected,
    /// Mullvad: disconnected with traffic blocked.
    Blocked,
    /// Mullvad: the daemon reports an error.
    Error,
    /// Tailscale: signed out.
    NeedsLogin,
    /// Tailscale: connected through an exit node.
    ExitNodeActive,
    /// Tailscale: the chosen exit node is offline.
    ExitNodeOffline,
    /// The program did not answer, or said something unexpected.
    Unavailable,
}

/// One peer of a Tailscale network, or this machine.
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Node {
    pub id: String,
    pub name: String,
    pub dns: String,
    pub ips: Vec<String>,
    pub os: String,
    pub online: bool,
    pub is_self: bool,
    pub exit_option: bool,
    pub exit: bool,
    /// `Mullvad`, `VPN provider` or empty.
    pub provider: String,
    pub country: String,
    pub country_code: String,
    pub city: String,
}

/// A row of the control centre's VPN list.
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Provider {
    /// `mullvad`, `tailscale` or `nm:<uuid>`.
    pub id: String,
    pub name: String,
    pub connected: bool,
    pub status: Status,
    /// The country Mullvad is connected to.
    pub country: String,
    pub can_toggle: bool,
    pub nodes: Vec<Node>,
    pub exit_node: String,
    /// Tailscale flags by their `tailscale set` names (`accept-dns`, ...).
    pub preferences: BTreeMap<String, bool>,
}

impl Provider {
    fn bare(id: &str, name: &str) -> Self {
        Self {
            id: id.to_string(),
            name: name.to_string(),
            connected: false,
            status: Status::Unavailable,
            country: String::new(),
            can_toggle: false,
            nodes: Vec::new(),
            exit_node: String::new(),
            preferences: BTreeMap::new(),
        }
    }
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// A `mullvad status --json` document as a row.
pub fn mullvad_row(data: &Value) -> Provider {
    let state = data
        .get("state")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let details = data.get("details").cloned().unwrap_or(Value::Null);
    let location = details.get("location").cloned().unwrap_or(Value::Null);
    let status = match state {
        "connected" => Status::Connected,
        "connecting" => Status::Connecting,
        "disconnecting" => Status::Disconnecting,
        "disconnected" if details.get("locked_down").and_then(Value::as_bool) == Some(true) => {
            Status::Blocked
        }
        "disconnected" => Status::Disconnected,
        "error" => Status::Error,
        _ => Status::Unavailable,
    };
    Provider {
        connected: state == "connected",
        status,
        country: if state == "connected" {
            text(&location, "country")
        } else {
            String::new()
        },
        can_toggle: matches!(state, "connected" | "disconnected" | "error"),
        ..Provider::bare("mullvad", "Mullvad")
    }
}

/// A `tailscale status --json` document, with `tailscale debug prefs` when
/// available, as a row.
pub fn tailscale_row(data: &Value, prefs: Option<&Value>) -> Provider {
    let backend = data
        .get("BackendState")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let connected = backend == "Running";
    let exit = data.get("ExitNodeStatus").filter(|value| !value.is_null());
    let status = match (backend, exit) {
        ("Running", Some(exit)) => {
            if exit.get("Online").and_then(Value::as_bool) == Some(true) {
                Status::ExitNodeActive
            } else {
                Status::ExitNodeOffline
            }
        }
        ("Running", None) => Status::Connected,
        ("Stopped", _) => Status::Disconnected,
        ("NeedsLogin", _) => Status::NeedsLogin,
        _ => Status::Unavailable,
    };
    let mut nodes = Vec::new();
    let mut peers: Vec<(Value, bool)> = Vec::new();
    peers.push((data.get("Self").cloned().unwrap_or(Value::Null), true));
    if let Some(map) = data.get("Peer").and_then(Value::as_object) {
        peers.extend(map.values().cloned().map(|peer| (peer, false)));
    }
    for (peer, is_self) in peers {
        let Some(id) = peer
            .get("ID")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        let location = peer.get("Location").cloned().unwrap_or(Value::Null);
        let tagged_mullvad = peer
            .get("Tags")
            .and_then(Value::as_array)
            .is_some_and(|tags| tags.iter().any(|tag| tag == "tag:mullvad-exit-node"));
        let provider = if tagged_mullvad {
            "Mullvad"
        } else if location.is_object() && !location.as_object().unwrap().is_empty() {
            "VPN provider"
        } else {
            ""
        };
        let dns = text(&peer, "DNSName").trim_end_matches('.').to_string();
        let host = text(&peer, "HostName");
        nodes.push(Node {
            id: id.to_string(),
            name: if host.is_empty() { dns.clone() } else { host },
            dns,
            ips: peer
                .get("TailscaleIPs")
                .and_then(Value::as_array)
                .map(|ips| {
                    ips.iter()
                        .filter_map(|ip| ip.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            os: text(&peer, "OS"),
            online: peer.get("Online").and_then(Value::as_bool) == Some(true),
            is_self,
            exit_option: peer.get("ExitNodeOption").and_then(Value::as_bool) == Some(true),
            exit: peer.get("ExitNode").and_then(Value::as_bool) == Some(true),
            provider: provider.to_string(),
            country: text(&location, "Country"),
            country_code: text(&location, "CountryCode"),
            city: text(&location, "City"),
        });
    }
    nodes.sort_by_key(|node| (!node.is_self, !node.online, node.name.to_lowercase()));
    let flags = [
        ("accept-dns", "CorpDNS"),
        ("accept-routes", "RouteAll"),
        ("shields-up", "ShieldsUp"),
        ("exit-node-allow-lan-access", "ExitNodeAllowLANAccess"),
    ];
    let preferences = flags
        .iter()
        .filter_map(|(flag, key)| Some((flag.to_string(), prefs?.get(*key)?.as_bool()?)))
        .collect();
    let exit_node = prefs
        .and_then(|prefs| prefs.get("ExitNodeID"))
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .or_else(|| {
            exit.and_then(|exit| exit.get("ID"))
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_default();
    Provider {
        connected,
        status,
        can_toggle: matches!(backend, "Running" | "Stopped"),
        nodes,
        exit_node,
        preferences,
        ..Provider::bare("tailscale", "Tailscale")
    }
}

/// The VPNs the control centre lists: Mullvad and Tailscale when installed,
/// then the NetworkManager profiles.
pub struct Vpns<P: Programs = PathPrograms> {
    programs: P,
    network: Option<NetworkManager>,
}

impl Vpns<PathPrograms> {
    pub fn new(network: Option<NetworkManager>) -> Self {
        Self::with_programs(PathPrograms, network)
    }
}

impl<P: Programs> Vpns<P> {
    pub fn with_programs(programs: P, network: Option<NetworkManager>) -> Self {
        Self { programs, network }
    }

    fn json(&self, program: &str, args: &[&str]) -> Result<Value> {
        let text = self.programs.run(program, args, READ)?;
        serde_json::from_str(&text).map_err(|error| Error::invalid(error.to_string()))
    }

    /// Every VPN row. A provider whose program fails shows as unavailable.
    pub fn rows(&self) -> Vec<Provider> {
        let mut rows = Vec::new();
        if self.programs.exists("mullvad") {
            rows.push(
                self.json("mullvad", &["status", "--json"])
                    .map(|data| mullvad_row(&data))
                    .unwrap_or_else(|_| Provider::bare("mullvad", "Mullvad")),
            );
        }
        if self.programs.exists("tailscale") {
            rows.push(match self.json("tailscale", &["status", "--json"]) {
                Ok(data) => {
                    let prefs = self.json("tailscale", &["debug", "prefs"]).ok();
                    tailscale_row(&data, prefs.as_ref())
                }
                Err(_) => Provider::bare("tailscale", "Tailscale"),
            });
        }
        if let Some(network) = &self.network {
            if let Ok(overview) = network.overview() {
                let has_mullvad = rows.iter().any(|row| row.id == "mullvad");
                for vpn in overview.vpns {
                    // Mullvad's own WireGuard profile is the Mullvad row.
                    if vpn.device == "wg-mullvad" && has_mullvad {
                        continue;
                    }
                    rows.push(profile_row(&vpn));
                }
            }
        }
        rows
    }

    /// Connect or disconnect the row `id`.
    pub fn set_connected(&self, id: &str, on: bool) -> Result<()> {
        let row = self
            .rows()
            .into_iter()
            .find(|row| row.id == id && row.can_toggle)
            .ok_or_else(|| Error::not_found("This connection is unavailable."))?;
        match row.id.as_str() {
            "mullvad" => self
                .programs
                .run("mullvad", &[if on { "connect" } else { "disconnect" }], ACT)
                .map(|_| ()),
            "tailscale" => self
                .programs
                .run("tailscale", &[if on { "up" } else { "down" }], ACT)
                .map(|_| ()),
            other => {
                let uuid = other.strip_prefix("nm:").unwrap_or(other);
                let network = self
                    .network
                    .as_ref()
                    .ok_or_else(|| Error::unavailable("NetworkManager is not available"))?;
                if on {
                    network.up_by_uuid(uuid, Duration::from_secs(10))
                } else {
                    network.disconnect(uuid)
                }
            }
        }
    }

    /// Choose Tailscale's exit node by peer id; an empty id stops using one.
    /// The id is checked against the daemon's current peers, not a stale list.
    pub fn set_tailscale_exit_node(&self, id: &str) -> Result<()> {
        let data = self.json("tailscale", &["status", "--json"])?;
        require_signed_in(&data)?;
        let value = if id.is_empty() {
            String::new()
        } else {
            let peer = data
                .get("Peer")
                .and_then(Value::as_object)
                .into_iter()
                .flat_map(|peers| peers.values())
                .find(|peer| {
                    peer.get("ID").and_then(Value::as_str) == Some(id)
                        && peer.get("ExitNodeOption").and_then(Value::as_bool) == Some(true)
                        && peer.get("Online").and_then(Value::as_bool) == Some(true)
                })
                .ok_or_else(|| Error::not_found("That exit node is no longer available."))?;
            let address = peer
                .get("TailscaleIPs")
                .and_then(Value::as_array)
                .and_then(|ips| ips.first())
                .and_then(Value::as_str)
                .ok_or_else(|| Error::not_found("That exit node is no longer available."))?;
            address
                .parse::<IpAddr>()
                .map_err(|_| Error::invalid("That exit node has no usable address."))?
                .to_string()
        };
        self.programs
            .run("tailscale", &["set", &format!("--exit-node={value}")], ACT)
            .map(|_| ())
    }

    /// Set one of Tailscale's flags: `accept-dns`, `accept-routes`,
    /// `shields-up` or `exit-node-allow-lan-access`.
    pub fn set_tailscale_flag(&self, flag: &str, on: bool) -> Result<()> {
        if !matches!(
            flag,
            "accept-dns" | "accept-routes" | "shields-up" | "exit-node-allow-lan-access"
        ) {
            return Err(Error::invalid("Unknown Tailscale setting."));
        }
        let data = self.json("tailscale", &["status", "--json"])?;
        require_signed_in(&data)?;
        self.programs
            .run("tailscale", &["set", &format!("--{flag}={on}")], ACT)
            .map(|_| ())
    }
}

fn require_signed_in(data: &Value) -> Result<()> {
    match data.get("BackendState").and_then(Value::as_str) {
        Some("Running" | "Stopped") => Ok(()),
        _ => Err(Error::failed(
            "Tailscale must be signed in before changing settings.",
        )),
    }
}

fn profile_row(vpn: &Vpn) -> Provider {
    Provider {
        connected: vpn.active,
        status: if vpn.active {
            Status::Connected
        } else {
            Status::Disconnected
        },
        can_toggle: true,
        ..Provider::bare(&format!("nm:{}", vpn.uuid), &vpn.name)
    }
}
