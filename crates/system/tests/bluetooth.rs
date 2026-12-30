//! The Bluetooth backend against a fake BlueZ on a private bus.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use bingux_system::ErrorKind;
use bingux_system::bluetooth::{Block, Bluetooth};
use bingux_system::testing::{Fake, PrivateBus, eventually, object_path};
use zbus::OwnedObjectPath;

const ADAPTER: &str = "/org/bluez/hci0";
const MAC: &str = "00:11:22:33:44:55";

struct Scene {
    bus: PrivateBus,
    fake: Fake,
    dir: std::path::PathBuf,
}

fn device(fake: &Fake, mac: &str, name: &str, paired: bool, connected: bool) -> String {
    let path = format!("{ADAPTER}/dev_{}", mac.replace(':', "_"));
    let iface = "org.bluez.Device1";
    fake.set(&path, iface, "Address", mac.to_string());
    fake.set(&path, iface, "Alias", name.to_string());
    fake.set(&path, iface, "Name", format!("{name} (hardware)"));
    fake.set(&path, iface, "Adapter", object_path(ADAPTER));
    fake.set(&path, iface, "Paired", paired);
    fake.set(&path, iface, "Connected", connected);
    fake.set(&path, iface, "Trusted", paired);
    fake.set(&path, iface, "Icon", "audio-headset".to_string());
    path
}

fn scene(tag: &str) -> Scene {
    let bus = PrivateBus::start();
    let fake = Fake::start(&bus.bus(), Some("org.bluez"));
    fake.object_manager("/");
    let adapter = "org.bluez.Adapter1";
    fake.set(ADAPTER, adapter, "Powered", true);
    fake.set(ADAPTER, adapter, "Discoverable", false);
    fake.set(ADAPTER, adapter, "Discovering", false);
    fake.set(ADAPTER, adapter, "Alias", "kieran-laptop".to_string());
    let headset = device(&fake, MAC, "Headphones", true, true);
    fake.set(&headset, "org.bluez.Battery1", "Percentage", 90u8);
    device(&fake, "00:11:22:33:44:66", "keyboard", true, false);
    device(&fake, "AA:BB:CC:DD:EE:FF", "Speaker", false, false);
    let dir = std::env::temp_dir().join(format!("bingux-bt-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("class/hci0")).unwrap();
    std::fs::create_dir_all(dir.join("rfkill/rfkill0")).unwrap();
    std::fs::write(dir.join("rfkill/rfkill0/type"), "wlan").unwrap();
    std::fs::write(dir.join("hostname"), "workstation\n").unwrap();
    Scene { bus, fake, dir }
}

fn bluetooth(scene: &Scene) -> Bluetooth {
    Bluetooth::new(scene.bus.bus()).with_kernel_paths(
        scene.dir.join("class"),
        scene.dir.join("rfkill"),
        scene.dir.join("hostname"),
    )
}

#[test]
fn state_lists_the_adapter_and_its_devices_sorted_by_name() {
    let scene = scene("state");
    let state = bluetooth(&scene).state().unwrap();
    let adapter = state.adapter.unwrap();
    assert!(adapter.powered && !adapter.discoverable);
    assert_eq!(adapter.alias, "kieran-laptop");
    assert_eq!(state.blocked, None);
    let names: Vec<_> = state.devices.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["Headphones", "keyboard", "Speaker"]);
    let headphones = &state.devices[0];
    assert_eq!(headphones.mac, MAC);
    assert!(headphones.paired && headphones.connected && headphones.trusted);
    assert_eq!(headphones.battery, Some(90));
    assert_eq!(headphones.icon, "audio-headset");
    assert_eq!(state.devices[1].battery, None);
    assert!(!state.devices[2].paired);
}

#[test]
fn an_adapter_without_an_alias_shows_the_host_name() {
    let scene = scene("alias");
    scene
        .fake
        .set(ADAPTER, "org.bluez.Adapter1", "Alias", String::new());
    let state = bluetooth(&scene).state().unwrap();
    assert_eq!(state.adapter.unwrap().alias, "workstation");
}

#[test]
fn a_computer_without_a_controller_has_an_empty_state() {
    let scene = scene("none");
    std::fs::remove_dir_all(scene.dir.join("class/hci0")).unwrap();
    let state = bluetooth(&scene).state().unwrap();
    assert!(state.adapter.is_none() && state.devices.is_empty());
}

#[test]
fn a_blocked_radio_is_reported_hardware_first() {
    let scene = scene("block");
    let rfkill = scene.dir.join("rfkill/rfkill1");
    std::fs::create_dir_all(&rfkill).unwrap();
    std::fs::write(rfkill.join("type"), "bluetooth").unwrap();
    std::fs::write(rfkill.join("soft"), "1").unwrap();
    std::fs::write(rfkill.join("hard"), "0").unwrap();
    assert_eq!(
        bluetooth(&scene).state().unwrap().blocked,
        Some(Block::Software)
    );
    std::fs::write(rfkill.join("hard"), "1").unwrap();
    assert_eq!(
        bluetooth(&scene).state().unwrap().blocked,
        Some(Block::Hardware)
    );
}

#[test]
fn switches_and_names_are_written_to_bluez() {
    let scene = scene("set");
    let bluetooth = bluetooth(&scene);
    bluetooth.set_powered(false).unwrap();
    bluetooth.set_trusted(MAC, false).unwrap();
    bluetooth.rename(MAC, "Cans").unwrap();
    let value = |path: &str, iface: &str, name: &str| scene.fake.value(path, iface, name).unwrap();
    assert!(!bool::try_from(value(ADAPTER, "org.bluez.Adapter1", "Powered")).unwrap());
    let headset = format!("{ADAPTER}/dev_00_11_22_33_44_55");
    assert!(!bool::try_from(value(&headset, "org.bluez.Device1", "Trusted")).unwrap());
    assert_eq!(
        String::try_from(value(&headset, "org.bluez.Device1", "Alias")).unwrap(),
        "Cans"
    );
}

#[test]
fn connecting_pairing_and_forgetting_call_bluez() {
    let scene = scene("act");
    let calls = Arc::new(Mutex::new(Vec::new()));
    for member in ["Connect", "Disconnect", "Pair"] {
        let calls = calls.clone();
        scene
            .fake
            .method("org.bluez.Device1", member, move |_, path, _: ()| {
                calls.lock().unwrap().push(format!("{member} {path}"));
                Ok(())
            });
    }
    {
        let calls = calls.clone();
        scene.fake.method(
            "org.bluez.Adapter1",
            "RemoveDevice",
            move |_, _, (device,): (OwnedObjectPath,)| {
                calls.lock().unwrap().push(format!("RemoveDevice {device}"));
                Ok(())
            },
        );
    }
    let bluetooth = bluetooth(&scene);
    bluetooth.connect(MAC).unwrap();
    bluetooth.disconnect(MAC).unwrap();
    bluetooth.pair_and_connect("AA:BB:CC:DD:EE:FF").unwrap();
    bluetooth.remove("AA:BB:CC:DD:EE:FF").unwrap();
    let speaker = format!("{ADAPTER}/dev_AA_BB_CC_DD_EE_FF");
    assert_eq!(
        *calls.lock().unwrap(),
        [
            format!("Connect {ADAPTER}/dev_00_11_22_33_44_55"),
            format!("Disconnect {ADAPTER}/dev_00_11_22_33_44_55"),
            format!("Pair {speaker}"),
            format!("Connect {speaker}"),
            format!("RemoveDevice {speaker}"),
        ]
    );
}

#[test]
fn bluez_errors_keep_their_names_for_the_caller_to_match() {
    let scene = scene("err");
    scene.fake.method(
        "org.bluez.Device1",
        "Connect",
        |_, path, _: ()| -> Result<(), _> {
            if path.ends_with("dev_00_11_22_33_44_55") {
                Err((
                    "org.bluez.Error.InProgress".to_string(),
                    "Operation already in progress".to_string(),
                ))
            } else {
                Err((
                    "org.bluez.Error.DoesNotExist".to_string(),
                    "Does Not Exist".to_string(),
                ))
            }
        },
    );
    scene.fake.method(
        "org.bluez.Device1",
        "Pair",
        |_, _, _: ()| -> Result<(), _> {
            Err((
                "org.bluez.Error.AuthenticationFailed".to_string(),
                "Authentication Failed".to_string(),
            ))
        },
    );
    let bluetooth = bluetooth(&scene);
    let error = bluetooth.connect(MAC).unwrap_err();
    assert!(error.message.contains("org.bluez.Error.InProgress"));
    assert!(error.message.contains("already in progress"));
    let error = bluetooth.pair_and_connect(MAC).unwrap_err();
    assert!(error.message.to_lowercase().contains("authentic"));
    assert_eq!(
        bluetooth.connect("11:11:11:11:11:11").unwrap_err().kind,
        ErrorKind::NotFound
    );
}

#[test]
fn a_scan_makes_the_computer_visible_until_it_is_dropped() {
    let scene = scene("scan");
    let log = Arc::new(Mutex::new(Vec::new()));
    for member in ["StartDiscovery", "StopDiscovery"] {
        let log = log.clone();
        scene
            .fake
            .method("org.bluez.Adapter1", member, move |_, _, _: ()| {
                log.lock().unwrap().push(member);
                Ok(())
            });
    }
    let bluetooth = bluetooth(&scene);
    let scan = bluetooth.scan().unwrap();
    let discoverable = || {
        bool::try_from(
            scene
                .fake
                .value(ADAPTER, "org.bluez.Adapter1", "Discoverable")
                .unwrap(),
        )
        .unwrap()
    };
    assert!(discoverable());
    assert_eq!(
        u32::try_from(
            scene
                .fake
                .value(ADAPTER, "org.bluez.Adapter1", "DiscoverableTimeout")
                .unwrap()
        )
        .unwrap(),
        0
    );
    drop(scan);
    assert!(!discoverable());
    assert_eq!(*log.lock().unwrap(), ["StartDiscovery", "StopDiscovery"]);
}

#[test]
fn the_watch_fires_for_a_device_that_appears() {
    let scene = scene("watch");
    let bluetooth = bluetooth(&scene);
    let watch = bluetooth.watch().unwrap();
    assert!(!watch.wait(Duration::from_millis(100)));
    scene.fake.update(
        &format!("{ADAPTER}/dev_00_11_22_33_44_66"),
        "org.bluez.Device1",
        "Connected",
        true,
    );
    assert!(watch.wait(Duration::from_secs(5)));
    eventually("the connected keyboard", || {
        bluetooth
            .state()
            .map(|state| {
                state
                    .devices
                    .iter()
                    .any(|d| d.name == "keyboard" && d.connected)
            })
            .unwrap_or(false)
    });
}

#[test]
fn a_watch_of_groups_says_which_group_heard() {
    use bingux_system::SignalRule;
    let scene = scene("groups");
    // Group 0 is BlueZ's signals and group 1 a service that never speaks, on one watch with one thread.
    let silent = vec![SignalRule {
        sender: Some("org.example.Silent".into()),
        ..SignalRule::default()
    }];
    let watch = scene
        .bus
        .bus()
        .watch_groups(&[Bluetooth::signals(), silent])
        .unwrap();
    assert_eq!(watch.wait_groups(Duration::from_millis(100)), 0);
    scene.fake.update(
        &format!("{ADAPTER}/dev_00_11_22_33_44_66"),
        "org.bluez.Device1",
        "Connected",
        true,
    );
    assert_eq!(watch.wait_groups(Duration::from_secs(5)), 0b01);
}
