//! VPN: profile settings over D-Bus, and the providers with programs of their own.

mod support;

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use bingux_system::network::NetworkManager;
use bingux_system::testing::array_of;
use bingux_system::vpn::{ConnectionSettings, Programs, Status, Vpns};
use bingux_system::{Error, ErrorKind};
use serde_json::json;
use support::*;
use zbus::Variant;

const UUID: &str = "11111111-1111-4111-8111-111111111111";

fn peer(key: &str, ips: &[&str]) -> Variant<'static> {
    dict(vec![
        ("public-key", Variant::from(key.to_string())),
        (
            "allowed-ips",
            Variant::from(ips.iter().map(|ip| ip.to_string()).collect::<Vec<_>>()),
        ),
        (
            "endpoint",
            Variant::from("vpn.example.org:51820".to_string()),
        ),
        ("persistent-keepalive", Variant::from(25u32)),
    ])
}

fn wireguard_scene() -> (Nm, String) {
    let nm = start();
    let path = add_saved(
        &nm,
        profile(
            "Work",
            UUID,
            "wireguard",
            vec![
                (
                    "wireguard",
                    vec![(
                        "peers",
                        array_of("a{sv}", vec![peer("KEY1", &["10.0.0.0/24"])]),
                    )],
                ),
                (
                    "ipv4",
                    vec![("method", Variant::from("manual".to_string()))],
                ),
            ],
        ),
    );
    (nm, path)
}

#[test]
fn settings_are_read_in_the_busctl_json_shape() {
    let (nm, path) = wireguard_scene();
    let settings = ConnectionSettings::new(nm.bus());
    assert_eq!(settings.connection_path(UUID).unwrap(), path);
    assert_eq!(
        settings
            .connection_path("00000000-0000-4000-8000-000000000000")
            .unwrap_err()
            .kind,
        ErrorKind::NotFound
    );
    let all = settings.get_settings(&path).unwrap();
    assert_eq!(
        all["connection"]["id"],
        json!({"type": "s", "data": "Work"})
    );
    assert_eq!(
        all["ipv4"]["method"],
        json!({"type": "s", "data": "manual"})
    );
    assert_eq!(
        all["wireguard"]["peers"],
        json!({
            "type": "aa{sv}",
            "data": [{
                "public-key": {"type": "s", "data": "KEY1"},
                "allowed-ips": {"type": "as", "data": ["10.0.0.0/24"]},
                "endpoint": {"type": "s", "data": "vpn.example.org:51820"},
                "persistent-keepalive": {"type": "u", "data": 25}
            }]
        })
    );
    let secrets = settings.get_secrets(&path, "wireguard").unwrap();
    assert!(secrets.get("wireguard").is_some());
}

#[test]
fn settings_written_back_replace_the_profile() {
    let (nm, path) = wireguard_scene();
    let settings = ConnectionSettings::new(nm.bus());
    let mut all = settings.get_settings(&path).unwrap();
    all["wireguard"]["peers"]["data"][0]["allowed-ips"]["data"] =
        json!(["10.0.0.0/24", "192.168.5.0/24"]);
    all["wireguard"]["peers"]["data"]
        .as_array_mut()
        .unwrap()
        .push(json!({"public-key": {"type": "s", "data": "KEY2"}}));
    settings.update(&path, &all).unwrap();
    // A round trip through the service gives back what was written.
    assert_eq!(settings.get_settings(&path).unwrap(), all);
    // A value that does not match its type is refused before it is sent.
    let mut broken = all.clone();
    broken["ipv4"]["method"]["data"] = json!(7);
    assert_eq!(
        settings.update(&path, &broken).unwrap_err().kind,
        ErrorKind::Invalid
    );
}

/// Programs that answer from a table.
struct Fake {
    answers: HashMap<String, std::result::Result<String, String>>,
    ran: Mutex<Vec<String>>,
}

impl Fake {
    fn new(answers: &[(&str, std::result::Result<&str, &str>)]) -> Self {
        Self {
            answers: answers
                .iter()
                .map(|(key, answer)| {
                    (
                        key.to_string(),
                        answer.map(str::to_string).map_err(str::to_string),
                    )
                })
                .collect(),
            ran: Mutex::default(),
        }
    }
}

impl Programs for Fake {
    fn exists(&self, program: &str) -> bool {
        self.answers
            .keys()
            .any(|key| key.split(' ').next() == Some(program))
    }

    fn run(&self, program: &str, args: &[&str], _: Duration) -> bingux_system::Result<String> {
        let key = format!("{program} {}", args.join(" "));
        self.ran.lock().unwrap().push(key.clone());
        match self.answers.get(&key) {
            Some(Ok(text)) => Ok(text.clone()),
            Some(Err(text)) => Err(Error::failed(text.clone())),
            None => Err(Error::failed(format!("not scripted: {key}"))),
        }
    }
}

const MULLVAD: &str = r#"{"state":"connected","details":{"location":{"country":"Sweden"}}}"#;
const TAILSCALE: &str = r#"{
  "BackendState": "Running",
  "ExitNodeStatus": {"ID": "n3", "Online": true},
  "Self": {"ID": "n1", "HostName": "laptop", "DNSName": "laptop.tail.ts.net.", "TailscaleIPs": ["100.64.0.1"], "OS": "linux", "Online": true},
  "Peer": {
    "k2": {"ID": "n2", "HostName": "nas", "DNSName": "nas.tail.ts.net.", "TailscaleIPs": ["100.64.0.2"], "OS": "linux", "Online": false},
    "k3": {"ID": "n3", "HostName": "se-sto-wg-001", "TailscaleIPs": ["100.64.0.3"], "Online": true, "ExitNodeOption": true, "ExitNode": true,
           "Tags": ["tag:mullvad-exit-node"], "Location": {"Country": "Sweden", "CountryCode": "SE", "City": "Stockholm"}}
  }
}"#;
const PREFS: &str = r#"{"CorpDNS": true, "RouteAll": false, "ShieldsUp": false, "ExitNodeAllowLANAccess": true, "ExitNodeID": "n3"}"#;

#[test]
fn providers_are_read_like_the_control_centre_reads_them() {
    let programs = Fake::new(&[
        ("mullvad status --json", Ok(MULLVAD)),
        ("tailscale status --json", Ok(TAILSCALE)),
        ("tailscale debug prefs", Ok(PREFS)),
    ]);
    let rows = Vpns::with_programs(programs, None).rows();
    assert_eq!(rows.len(), 2);
    let mullvad = &rows[0];
    assert_eq!(mullvad.id, "mullvad");
    assert!(mullvad.connected && mullvad.can_toggle);
    assert_eq!(mullvad.status, Status::Connected);
    assert_eq!(mullvad.country, "Sweden");

    let tailscale = &rows[1];
    assert!(tailscale.connected);
    assert_eq!(tailscale.status, Status::ExitNodeActive);
    assert_eq!(tailscale.exit_node, "n3");
    assert!(tailscale.preferences["accept-dns"]);
    assert!(!tailscale.preferences["accept-routes"]);
    // This machine first, then online peers, then offline ones.
    let names: Vec<_> = tailscale.nodes.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(names, ["laptop", "se-sto-wg-001", "nas"]);
    let exit = &tailscale.nodes[1];
    assert_eq!(exit.provider, "Mullvad");
    assert_eq!(
        (
            exit.country.as_str(),
            exit.country_code.as_str(),
            exit.city.as_str()
        ),
        ("Sweden", "SE", "Stockholm")
    );
    assert!(exit.exit && exit.exit_option);
    assert_eq!(tailscale.nodes[0].dns, "laptop.tail.ts.net");
}

#[test]
fn a_provider_whose_program_fails_reads_unavailable() {
    let programs = Fake::new(&[("mullvad status --json", Err("daemon not running"))]);
    let rows = Vpns::with_programs(programs, None).rows();
    assert_eq!(rows[0].status, Status::Unavailable);
    assert!(!rows[0].connected && !rows[0].can_toggle);
}

#[test]
fn mullvad_states() {
    let row = |text: &str| bingux_system::vpn::mullvad_row(&serde_json::from_str(text).unwrap());
    assert_eq!(
        row(r#"{"state":"disconnected","details":{"locked_down":true}}"#).status,
        Status::Blocked
    );
    assert!(!row(r#"{"state":"connecting"}"#).can_toggle);
    assert!(row(r#"{"state":"error"}"#).can_toggle);
    assert_eq!(row(r#"{"state":"surprise"}"#).status, Status::Unavailable);
}

#[test]
fn toggles_run_the_providers_programs() {
    let programs = Fake::new(&[
        ("mullvad status --json", Ok(MULLVAD)),
        ("mullvad disconnect", Ok("")),
        ("tailscale status --json", Ok(TAILSCALE)),
        ("tailscale debug prefs", Ok(PREFS)),
        ("tailscale down", Ok("")),
        ("tailscale set --exit-node=100.64.0.3", Ok("")),
        ("tailscale set --exit-node=", Ok("")),
        ("tailscale set --shields-up=true", Ok("")),
    ]);
    let vpns = Vpns::with_programs(programs, None);
    vpns.set_connected("mullvad", false).unwrap();
    vpns.set_connected("tailscale", false).unwrap();
    assert_eq!(
        vpns.set_connected("nope", true).unwrap_err().kind,
        ErrorKind::NotFound
    );
    vpns.set_tailscale_exit_node("n3").unwrap();
    vpns.set_tailscale_exit_node("").unwrap();
    // A peer that is offline, or not an exit option, is refused against the
    // daemon's current state.
    assert_eq!(
        vpns.set_tailscale_exit_node("n2").unwrap_err().kind,
        ErrorKind::NotFound
    );
    vpns.set_tailscale_flag("shields-up", true).unwrap();
    assert_eq!(
        vpns.set_tailscale_flag("made-up", true).unwrap_err().kind,
        ErrorKind::Invalid
    );
}

#[test]
fn networkmanager_profiles_join_the_list_and_toggle() {
    let (nm, _) = wireguard_scene();
    let manager = NetworkManager::new(nm.bus());
    let programs = Fake::new(&[("mullvad status --json", Ok(MULLVAD))]);
    let vpns = Vpns::with_programs(programs, Some(manager));
    let rows = vpns.rows();
    assert_eq!(rows.len(), 2);
    let work = &rows[1];
    assert_eq!(work.id, format!("nm:{UUID}"));
    assert!(!work.connected && work.can_toggle);
    vpns.set_connected(&work.id, true).unwrap();
    assert!(vpns.rows()[1].connected);
    vpns.set_connected(&format!("nm:{UUID}"), false).unwrap();
    assert!(!vpns.rows()[1].connected);
}
