//! The network backend against a fake NetworkManager on a private bus.

mod support;

use std::time::Duration;

use bingux_system::ErrorKind;
use bingux_system::network::{DeviceKind, HiddenSecurity, NetworkManager, Security, VpnKind};
use bingux_system::testing::{array_of, eventually, object_path};
use support::*;
use zbus::zvariant::Value;

const WIRELESS_AP_RSN_PSK: u32 = 0x108;
const RSN_SAE: u32 = 0x408;
const RSN_8021X: u32 = 0x208;

fn manager(nm: &Nm) -> NetworkManager {
    // A kernel view with a physical adapter and a virtual link. One folder for
    // each call: the tests run side by side, and one that cleared a shared
    // folder took the adapter from another's overview.
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("bingux-net-class-{}-{call}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("enp3s0/device")).unwrap();
    std::fs::create_dir_all(dir.join("veth0")).unwrap();
    NetworkManager::new(nm.bus()).with_kernel_paths(dir.join("none"), dir.join("none-dev"), dir)
}

fn with_scene() -> Nm {
    let nm = start();
    access_point(
        &nm.fake,
        1,
        "Home",
        82,
        0,
        WIRELESS_AP_RSN_PSK,
        5180,
        false,
        "A4:2B:B0:11:22:33",
    );
    access_point(
        &nm.fake,
        2,
        "Home",
        61,
        0,
        WIRELESS_AP_RSN_PSK,
        2437,
        false,
        "A4:2B:B0:99:99:99",
    );
    access_point(
        &nm.fake,
        3,
        "Neighbour",
        41,
        0,
        RSN_SAE,
        5745,
        false,
        "00:11:22:33:44:55",
    );
    access_point(
        &nm.fake,
        4,
        "Campus",
        70,
        0,
        RSN_8021X,
        5180,
        false,
        "01:01:01:01:01:01",
    );
    access_point(
        &nm.fake,
        5,
        "Cafe",
        55,
        0,
        0,
        2412,
        false,
        "AA:BB:CC:DD:EE:FF",
    );
    access_point(
        &nm.fake,
        6,
        "",
        30,
        0,
        WIRELESS_AP_RSN_PSK,
        2412,
        false,
        "02:02:02:02:02:02",
    );
    // The fake's GetAllAccessPoints lists 1 to 3; widen it to every access point.
    nm.fake.method(
        "org.freedesktop.NetworkManager.Device.Wireless",
        "GetAllAccessPoints",
        |_, _, _: ()| {
            Ok((1..=6)
                .map(|i| {
                    zbus::zvariant::OwnedObjectPath::try_from(format!("{ROOT}/AccessPoint/{i}"))
                        .unwrap()
                })
                .collect::<Vec<_>>())
        },
    );
    nm
}

#[test]
fn overview_reads_radios_devices_and_vpns() {
    let nm = start();
    // A connected wired device with addresses and a gateway.
    let eth = format!("{ROOT}/Devices/1");
    nm.fake.update(
        &eth,
        "org.freedesktop.NetworkManager.Device",
        "State",
        100u32,
    );
    nm.fake.set(
        &eth,
        "org.freedesktop.NetworkManager.Device",
        "Ip4Config",
        object_path(&format!("{ROOT}/IP4Config/1")),
    );
    nm.fake.set(
        &format!("{ROOT}/IP4Config/1"),
        "org.freedesktop.NetworkManager.IP4Config",
        "AddressData",
        array_of(
            "a{sv}",
            vec![dict(vec![
                ("address", Value::from("192.168.0.72".to_string())),
                ("prefix", Value::from(24u32)),
            ])],
        ),
    );
    nm.fake.set(
        &format!("{ROOT}/IP4Config/1"),
        "org.freedesktop.NetworkManager.IP4Config",
        "Gateway",
        "192.168.0.1".to_string(),
    );
    nm.fake.set(
        &format!("{ROOT}/IP4Config/1"),
        "org.freedesktop.NetworkManager.IP4Config",
        "NameserverData",
        array_of(
            "a{sv}",
            vec![dict(vec![("address", Value::from("1.1.1.1".to_string()))])],
        ),
    );
    add_saved(
        &nm,
        profile(
            "Work WireGuard",
            "11111111-1111-4111-8111-111111111111",
            "wireguard",
            vec![],
        ),
    );
    add_saved(
        &nm,
        profile(
            "Office OpenVPN",
            "22222222-2222-4222-8222-222222222222",
            "vpn",
            vec![(
                "vpn",
                vec![(
                    "service-type",
                    Value::from("org.freedesktop.NetworkManager.openvpn".to_string()),
                )],
            )],
        ),
    );
    add_saved(
        &nm,
        profile(
            "Wired",
            "33333333-3333-4333-8333-333333333333",
            "802-3-ethernet",
            vec![],
        ),
    );

    let overview = manager(&nm).overview().unwrap();
    assert_eq!(overview.state, "connected");
    assert_eq!(overview.connectivity, "full");
    assert_eq!(overview.wifi_hw, "enabled");
    assert!(overview.wifi_on);
    // `RadioFlags` says WLAN only: no mobile broadband radio.
    assert_eq!(overview.wwan_hw, "missing");
    assert!(!overview.airplane);

    // Loopback is not a connection a person manages, and neither is a veth
    // pair; the wired adapter with hardware behind it is.
    let names: Vec<_> = overview.devices.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["enp3s0", "wlan0"]);
    let wired = &overview.devices[0];
    assert_eq!(wired.kind, DeviceKind::Ethernet);
    assert_eq!(wired.state, "connected");
    assert!(wired.connected());
    assert_eq!(wired.speed, Some(1000));
    assert!(wired.carrier);
    assert_eq!(wired.mtu, Some(1500));
    assert_eq!(wired.ipv4, ["192.168.0.72/24"]);
    assert_eq!(wired.address4(), "192.168.0.72");
    assert_eq!(wired.gateway4, "192.168.0.1");
    assert_eq!(wired.dns, ["1.1.1.1"]);
    assert_eq!(wired.hwaddr, "3C:52:82:11:9A:F0");
    assert_eq!(overview.primary().map(|d| d.name.as_str()), Some("enp3s0"));
    assert_eq!(overview.wifi_device().unwrap().state, "disconnected");

    assert_eq!(overview.vpns.len(), 2);
    let wg = overview.vpn("Work WireGuard").unwrap();
    assert_eq!(wg.kind, VpnKind::WireGuard);
    assert!(!wg.active && !wg.activating && wg.autoconnect);
    let ovpn = overview.vpn("Office OpenVPN").unwrap();
    assert_eq!(
        ovpn.kind,
        VpnKind::Plugin("org.freedesktop.NetworkManager.openvpn".into())
    );
}

#[test]
fn wifi_merges_access_points_and_marks_saved_networks() {
    let nm = with_scene();
    add_saved(
        &nm,
        profile(
            "Home",
            "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            "802-11-wireless",
            vec![
                (
                    "802-11-wireless",
                    vec![("ssid", Value::from(b"Home".to_vec()))],
                ),
                (
                    "802-11-wireless-security",
                    vec![("key-mgmt", Value::from("wpa-psk".to_string()))],
                ),
            ],
        ),
    );
    add_saved(
        &nm,
        profile(
            "Hotspot",
            "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
            "802-11-wireless",
            vec![(
                "802-11-wireless",
                vec![
                    ("ssid", Value::from(b"Hotspot".to_vec())),
                    ("mode", Value::from("ap".to_string())),
                ],
            )],
        ),
    );
    // Joined to the weaker access point of "Home".
    nm.fake.update(
        &format!("{ROOT}/Devices/2"),
        "org.freedesktop.NetworkManager.Device.Wireless",
        "ActiveAccessPoint",
        object_path(&format!("{ROOT}/AccessPoint/2")),
    );

    let wifi = manager(&nm).wifi().unwrap();
    let names: Vec<_> = wifi.networks.iter().map(|n| n.ssid.as_str()).collect();
    // Sorted by name; the hidden (blank) name is dropped.
    assert_eq!(names, ["Cafe", "Campus", "Home", "Neighbour"]);
    let home = &wifi.networks[2];
    assert!(home.in_use && home.saved);
    // The joined access point describes the connection, not the louder one.
    assert_eq!(home.signal, 61);
    assert_eq!(home.band, "2.4 GHz");
    assert_eq!(home.bssid, "A4:2B:B0:99:99:99");
    assert_eq!(home.rate, "540 Mbit/s");
    assert_eq!(home.security, Security::Wpa2);
    assert_eq!(wifi.networks[3].security, Security::Wpa3);
    assert_eq!(wifi.networks[1].security, Security::Enterprise);
    assert_eq!(wifi.networks[0].security, Security::Open);
    assert!(!wifi.networks[3].saved);

    assert_eq!(wifi.saved.len(), 2);
    assert_eq!(wifi.saved[0].name, "Home");
    assert_eq!(wifi.saved[0].ssid, "Home");
    assert_eq!(wifi.saved[0].key_mgmt, "wpa-psk");
    assert!(wifi.saved[0].autoconnect && !wifi.saved[0].ap && !wifi.saved[0].active);
    assert_eq!(wifi.saved[0].metered, "unknown");
    assert!(wifi.saved[1].ap);
    // A hotspot does not make a network "saved".
    assert!(wifi.joinable().count() == 1);
}

#[test]
fn wifi_with_the_radio_off_reads_only_the_saved_profiles() {
    let nm = with_scene();
    nm.fake.update(ROOT, NM, "WirelessEnabled", false);
    let wifi = manager(&nm).wifi().unwrap();
    assert!(wifi.networks.is_empty());
}

#[test]
fn radios_and_scans_are_requested() {
    let nm = with_scene();
    let manager = manager(&nm);
    manager.set_wifi_enabled(false).unwrap();
    assert_eq!(
        nm.fake
            .value(ROOT, NM, "WirelessEnabled")
            .map(|v| bool::try_from(v).unwrap()),
        Some(false)
    );
    manager.set_wwan_enabled(true).unwrap();
    manager.rescan();
    assert!(
        nm.fake
            .calls()
            .iter()
            .any(|call| call.ends_with("Device.Wireless.RequestScan"))
    );
}

#[test]
fn connecting_a_saved_profile_waits_for_the_activation() {
    let nm = with_scene();
    let uuid = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    add_saved(&nm, profile("Home", uuid, "802-11-wireless", vec![]));
    let manager = manager(&nm);
    manager.connect_saved(uuid).unwrap();
    // The device is up and the profile is active.
    let wifi = manager.overview().unwrap();
    let device = wifi.wifi_device().unwrap();
    assert!(device.connected());
}

#[test]
fn a_refused_password_reads_as_nmcli_says_it() {
    let nm = with_scene();
    let uuid = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
    add_saved(&nm, profile("Wrong", uuid, "802-11-wireless", vec![]));
    // The device says "no secrets"; the active connection says "device disconnected".
    nm.world.lock().unwrap().failing.insert(uuid.into(), (7, 3));
    let error = manager(&nm).connect_saved(uuid).unwrap_err();
    assert_eq!(
        error.message,
        "Connection activation failed: (7) Secrets were required, but not provided."
    );
}

#[test]
fn a_vpn_failure_names_the_reason_of_the_active_connection() {
    let nm = with_scene();
    let uuid = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";
    add_saved(&nm, profile("Work", uuid, "vpn", vec![]));
    // No device reason; the active connection says "connection attempt timed out".
    nm.world.lock().unwrap().failing.insert(uuid.into(), (0, 6));
    let error = manager(&nm)
        .up_by_uuid(uuid, Duration::from_secs(5))
        .unwrap_err();
    assert_eq!(
        error.message,
        "Connection activation failed: (6) The connection attempt timed out."
    );
}

#[test]
fn an_activation_that_never_ends_times_out() {
    let nm = with_scene();
    let uuid = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";
    add_saved(&nm, profile("Stalled", uuid, "vpn", vec![]));
    // The fake never answers for this profile.
    nm.world
        .lock()
        .unwrap()
        .failing
        .insert(uuid.into(), (u32::MAX, 0));
    let error = manager(&nm)
        .up_by_uuid(uuid, Duration::from_secs(1))
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Timeout);
    assert_eq!(error.message, "Timeout expired (1 seconds)");
}

#[test]
fn an_unknown_profile_is_not_found() {
    let nm = with_scene();
    let error = manager(&nm)
        .connect_saved("eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee")
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::NotFound);
}

#[test]
fn joining_a_new_network_saves_a_profile_named_after_it() {
    let nm = with_scene();
    manager(&nm)
        .connect_new("Neighbour", Some("hunter22"))
        .unwrap();
    let world = nm.world.lock().unwrap();
    assert_eq!(world.profiles.len(), 1);
    let sections = &world.profiles[0].sections;
    assert_eq!(text(sections, "connection", "id"), "Neighbour");
    assert_eq!(text(sections, "connection", "type"), "802-11-wireless");
    // The network offers SAE only, so the profile asks for SAE.
    assert_eq!(
        text(sections, "802-11-wireless-security", "key-mgmt"),
        "sae"
    );
    assert_eq!(
        text(sections, "802-11-wireless-security", "psk"),
        "hunter22"
    );
}

#[test]
fn a_failed_join_removes_the_profile_it_created() {
    let nm = with_scene();
    // Every profile this join creates fails: its uuid is only known once added.
    nm.fake.method(NM, "AddAndActivateConnection", {
        let world = nm.world.clone();
        move |fake,
              _,
              (settings, device, _): (
            Sections,
            zbus::zvariant::OwnedObjectPath,
            zbus::zvariant::OwnedObjectPath,
        )| {
            let uuid = text(&settings, "connection", "uuid");
            let mut guard = world.lock().unwrap();
            guard.next += 1;
            let path = format!("{SETTINGS}/{}", guard.next);
            fake.interface(&path, "org.freedesktop.NetworkManager.Settings.Connection");
            guard.profiles.push(Saved {
                path: path.clone(),
                sections: settings,
            });
            let active = format!("{ROOT}/ActiveConnection/99");
            fake.set(
                &active,
                "org.freedesktop.NetworkManager.Connection.Active",
                "State",
                1u32,
            );
            let (fake2, device) = (fake.clone(), device.to_string());
            let active2 = active.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(60));
                fake2.emit(
                    &device,
                    "org.freedesktop.NetworkManager.Device",
                    "StateChanged",
                    &(120u32, 60u32, 7u32),
                );
                fake2.emit(
                    &active2,
                    "org.freedesktop.NetworkManager.Connection.Active",
                    "StateChanged",
                    &(4u32, 3u32),
                );
            });
            let _ = uuid;
            Ok((
                zbus::zvariant::OwnedObjectPath::try_from(path).unwrap(),
                zbus::zvariant::OwnedObjectPath::try_from(active).unwrap(),
            ))
        }
    });
    let error = manager(&nm)
        .connect_new("Neighbour", Some("wrong"))
        .unwrap_err();
    assert!(error.message.contains("(7) Secrets were required"));
    assert!(
        nm.world.lock().unwrap().profiles.is_empty(),
        "the profile of the failed join is deleted"
    );
}

#[test]
fn joining_a_network_out_of_range_says_so() {
    let nm = with_scene();
    let error = manager(&nm).connect_new("Nowhere", None).unwrap_err();
    assert_eq!(error.message, "No network with SSID 'Nowhere' found.");
}

#[test]
fn hidden_and_enterprise_joins_write_their_profiles() {
    let nm = with_scene();
    let manager = manager(&nm);
    manager
        .connect_hidden("Secret", HiddenSecurity::Wpa3, "pass1234")
        .unwrap();
    manager
        .connect_enterprise("Campus", "student", "pw")
        .unwrap();
    let world = nm.world.lock().unwrap();
    assert_eq!(world.profiles.len(), 2);
    let hidden = &world.profiles[0].sections;
    assert_eq!(text(hidden, "802-11-wireless-security", "key-mgmt"), "sae");
    assert_eq!(
        hidden["802-11-wireless"]["hidden"]
            .downcast_ref::<bool>()
            .ok(),
        Some(true)
    );
    let campus = &world.profiles[1].sections;
    assert_eq!(
        text(campus, "802-11-wireless-security", "key-mgmt"),
        "wpa-eap"
    );
    assert_eq!(text(campus, "802-1x", "identity"), "student");
    assert_eq!(text(campus, "802-1x", "phase2-auth"), "mschapv2");
}

#[test]
fn disconnect_forget_and_secrets() {
    let nm = with_scene();
    let uuid = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    add_saved(
        &nm,
        profile(
            "Home",
            uuid,
            "802-11-wireless",
            vec![(
                "802-11-wireless-security",
                vec![
                    ("key-mgmt", Value::from("wpa-psk".to_string())),
                    ("psk", Value::from("p:a\\ss;w,o\"rd1".to_string())),
                ],
            )],
        ),
    );
    let manager = manager(&nm);
    assert_eq!(
        manager.saved_secret(uuid, "wpa-psk").unwrap().as_deref(),
        Some("p:a\\ss;w,o\"rd1")
    );
    assert_eq!(manager.saved_secret(uuid, "").unwrap(), None);
    assert_eq!(manager.saved_secret(uuid, "wpa-eap").unwrap(), None);

    manager.connect_saved(uuid).unwrap();
    assert!(
        manager
            .overview()
            .unwrap()
            .wifi_device()
            .unwrap()
            .connection
            == "Home"
    );
    manager.disconnect(uuid).unwrap();
    assert_eq!(
        manager.disconnect(uuid).unwrap_err().kind,
        ErrorKind::NotFound,
        "a connection that is not active cannot be taken down"
    );

    manager.forget(uuid).unwrap();
    assert!(nm.world.lock().unwrap().profiles.is_empty());
}

#[test]
fn a_device_connects_and_disconnects() {
    let nm = with_scene();
    let manager = manager(&nm);
    manager.set_device_connected("enp3s0", false).unwrap();
    assert!(
        nm.fake
            .calls()
            .iter()
            .any(|c| c.ends_with("Device.Disconnect"))
    );
    assert_eq!(
        manager
            .set_device_connected("nope0", true)
            .unwrap_err()
            .kind,
        ErrorKind::NotFound
    );
}

#[test]
fn the_watch_fires_when_networkmanager_changes() {
    let nm = with_scene();
    let manager = manager(&nm);
    let watch = manager.watch().unwrap();
    assert!(
        !watch.wait(Duration::from_millis(100)),
        "nothing changed yet"
    );
    nm.fake.update(ROOT, NM, "Connectivity", 2u32);
    assert!(watch.wait(Duration::from_secs(5)));
    eventually("the new connectivity", || {
        manager
            .overview()
            .map(|o| o.connectivity == "portal")
            .unwrap_or(false)
    });
}

#[test]
fn airplane_mode_reads_and_writes_rfkill() {
    let nm = start();
    let dir = std::env::temp_dir().join(format!("bingux-rfkill-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (name, soft) in [("rfkill0", "1"), ("rfkill1", "1")] {
        std::fs::create_dir_all(dir.join(name)).unwrap();
        std::fs::write(dir.join(name).join("soft"), soft).unwrap();
    }
    let device = std::env::temp_dir().join(format!("bingux-dev-rfkill-{}", std::process::id()));
    std::fs::write(&device, b"").unwrap();
    let manager = NetworkManager::new(nm.bus()).with_kernel_paths(&dir, &device, dir.join("net"));
    assert!(manager.airplane());
    std::fs::write(dir.join("rfkill1").join("soft"), "0").unwrap();
    assert!(!manager.airplane(), "one radio is on: not airplane mode");
    manager.set_airplane(true).unwrap();
    // `struct rfkill_event`: idx, type ALL, op CHANGE_ALL, soft 1, hard 0.
    assert_eq!(std::fs::read(&device).unwrap(), [0, 0, 0, 0, 0, 3, 1, 0]);
    // No radios at all is not airplane mode.
    let empty = dir.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    assert!(
        !NetworkManager::new(nm.bus())
            .with_kernel_paths(&empty, &device, &empty)
            .airplane()
    );
}

#[test]
fn a_missing_service_is_unavailable() {
    let bus = bingux_system::testing::PrivateBus::start();
    let error = NetworkManager::new(bus.bus()).overview().err().unwrap();
    assert_eq!(error.kind, ErrorKind::Unavailable);
}

#[test]
fn connections_list_the_profiles_a_person_switches_on_and_off() {
    let nm = with_scene();
    let uuid = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    add_saved(&nm, profile("Home", uuid, "802-11-wireless", vec![]));
    add_saved(
        &nm,
        profile(
            "Bridge",
            "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
            "bridge",
            vec![],
        ),
    );
    add_saved(
        &nm,
        profile(
            "Wired",
            "cccccccc-cccc-4ccc-8ccc-cccccccccccc",
            "802-3-ethernet",
            vec![],
        ),
    );
    let manager = manager(&nm);
    let before = manager.connections().unwrap();
    let names: Vec<_> = before.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Home", "Wired"], "a bridge is not listed");
    assert!(before.iter().all(|c| c.device.is_empty()));
    manager.connect_saved(uuid).unwrap();
    let after = manager.connections().unwrap();
    assert_eq!(after[0].device, "wlan0");
    assert_eq!(after[0].kind, "802-11-wireless");
}
