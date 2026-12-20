//! The power backend against fake UPower and power-profiles services.

use std::collections::HashMap;

use bingux_system::ErrorKind;
use bingux_system::power::{BatteryState, Power, duration_text};
use bingux_system::testing::{Fake, PrivateBus, array_of, dict_sv};
use zbus::zvariant::{OwnedObjectPath, Value};

const UPOWER: &str = "org.freedesktop.UPower";
const DEVICE: &str = "org.freedesktop.UPower.Device";

fn upower(bus: &PrivateBus) -> Fake {
    let fake = Fake::start(&bus.bus(), Some(UPOWER));
    let mouse = "/org/freedesktop/UPower/devices/battery_hidpp_battery_0";
    let battery = "/org/freedesktop/UPower/devices/battery_BAT0";
    // A mouse's battery lists first and is not the laptop's.
    fake.set(mouse, DEVICE, "Type", 5u32);
    fake.set(battery, DEVICE, "Type", 2u32);
    fake.set(battery, DEVICE, "State", 2u32);
    fake.set(battery, DEVICE, "Percentage", 87.0f64);
    fake.set(battery, DEVICE, "TimeToEmpty", 8_280i64);
    fake.set(battery, DEVICE, "TimeToFull", 0i64);
    fake.set(battery, DEVICE, "Capacity", 93.4f64);
    fake.method(UPOWER, "EnumerateDevices", move |_, _, _: ()| {
        Ok(vec![
            OwnedObjectPath::try_from(mouse).unwrap(),
            OwnedObjectPath::try_from("/org/freedesktop/UPower/devices/DisplayDevice").unwrap(),
            OwnedObjectPath::try_from(battery).unwrap(),
        ])
    });
    fake.set(
        "/org/freedesktop/UPower/devices/DisplayDevice",
        DEVICE,
        "Type",
        2u32,
    );
    fake.method(
        DEVICE,
        "GetHistory",
        |_, _, (kind, timespan, resolution): (String, u32, u32)| {
            assert_eq!(
                (kind.as_str(), timespan, resolution),
                ("charge", 86_400, 600)
            );
            Ok(vec![
                (1_700_000_000u32, 91.0f64, 2u32),
                (1_700_000_600u32, 90.0f64, 2u32),
            ])
        },
    );
    fake
}

fn profiles(fake: &Fake, service: &str, path: &str) {
    let profile = |name: &str| dict_sv(vec![("Profile", Value::from(name.to_string()))]);
    fake.set(path, service, "ActiveProfile", "balanced".to_string());
    fake.set(
        path,
        service,
        "Profiles",
        array_of(
            "a{sv}",
            vec![
                profile("power-saver"),
                profile("balanced"),
                profile("performance"),
            ],
        ),
    );
}

#[test]
fn the_laptop_battery_is_read_with_its_history() {
    let bus = PrivateBus::start();
    let _fake = upower(&bus);
    let power = Power::new(bus.bus());
    let battery = power.battery().unwrap().expect("a battery");
    assert_eq!(battery.state, BatteryState::Discharging);
    assert_eq!(battery.state.word(), "discharging");
    assert_eq!(battery.percentage, 87.0);
    assert!((battery.fraction() - 0.87).abs() < 1e-9);
    assert_eq!(battery.time_to_empty, Some(8_280));
    assert_eq!(battery.time_to_full, None);
    assert_eq!(battery.capacity, Some(93.4));
    assert_eq!(duration_text(8_280), "2.3 hours");
    assert_eq!(duration_text(45), "45.0 seconds");
    assert_eq!(duration_text(750), "12.5 minutes");
    let history = power.charge_history(&battery).unwrap();
    assert_eq!(history, [(1_700_000_000.0, 91.0), (1_700_000_600.0, 90.0)]);
}

#[test]
fn a_computer_with_no_battery_has_none() {
    let bus = PrivateBus::start();
    let fake = Fake::start(&bus.bus(), Some(UPOWER));
    fake.method(UPOWER, "EnumerateDevices", |_, _, _: ()| {
        Ok(Vec::<OwnedObjectPath>::new())
    });
    assert!(Power::new(bus.bus()).battery().unwrap().is_none());
}

#[test]
fn power_modes_list_fastest_first_and_switch() {
    let bus = PrivateBus::start();
    let fake = Fake::start(&bus.bus(), Some("org.freedesktop.UPower.PowerProfiles"));
    profiles(
        &fake,
        "org.freedesktop.UPower.PowerProfiles",
        "/org/freedesktop/UPower/PowerProfiles",
    );
    let power = Power::new(bus.bus());
    let profiles = power.profiles().unwrap();
    assert_eq!(profiles.choices, ["performance", "balanced", "power-saver"]);
    assert_eq!(profiles.active, "balanced");
    power.set_profile("power-saver").unwrap();
    assert_eq!(power.profiles().unwrap().active, "power-saver");
}

#[test]
fn the_older_profiles_service_name_is_used_when_the_newer_is_absent() {
    let bus = PrivateBus::start();
    let fake = Fake::start(&bus.bus(), Some("net.hadess.PowerProfiles"));
    profiles(
        &fake,
        "net.hadess.PowerProfiles",
        "/net/hadess/PowerProfiles",
    );
    let power = Power::new(bus.bus());
    assert_eq!(power.profiles().unwrap().choices.len(), 3);
    power.set_profile("performance").unwrap();
    assert_eq!(
        String::try_from(
            fake.value(
                "/net/hadess/PowerProfiles",
                "net.hadess.PowerProfiles",
                "ActiveProfile"
            )
            .unwrap()
        )
        .unwrap(),
        "performance"
    );
}

#[test]
fn no_profiles_service_is_unavailable() {
    let bus = PrivateBus::start();
    let error = Power::new(bus.bus()).profiles().unwrap_err();
    assert_eq!(error.kind, ErrorKind::Unavailable);
    let _ = HashMap::<(), ()>::new();
}

#[test]
fn the_watch_fires_when_the_power_mode_changes() {
    let bus = PrivateBus::start();
    let fake = Fake::start(&bus.bus(), Some("org.freedesktop.UPower.PowerProfiles"));
    profiles(
        &fake,
        "org.freedesktop.UPower.PowerProfiles",
        "/org/freedesktop/UPower/PowerProfiles",
    );
    let watch = Power::new(bus.bus()).watch().unwrap();
    fake.update(
        "/org/freedesktop/UPower/PowerProfiles",
        "org.freedesktop.UPower.PowerProfiles",
        "ActiveProfile",
        "performance".to_string(),
    );
    assert!(watch.wait(std::time::Duration::from_secs(5)));
}
