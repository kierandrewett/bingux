//! A fake NetworkManager, scripted for the tests of `bingux-system`.
#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bingux_system::Bus;
use bingux_system::testing::{Fake, PrivateBus, array_of, dict_sv, object_path};
use zbus::{OwnedObjectPath, OwnedVariant, Variant};

pub const ROOT: &str = "/org/freedesktop/NetworkManager";
pub const NM: &str = "org.freedesktop.NetworkManager";
pub const SETTINGS: &str = "/org/freedesktop/NetworkManager/Settings";
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const CONNECTION: &str = "org.freedesktop.NetworkManager.Settings.Connection";

pub type Sections = HashMap<String, HashMap<String, OwnedVariant>>;

pub fn owned(value: impl Into<Variant<'static>>) -> OwnedVariant {
    let value: Variant<'static> = value.into();
    value.try_to_owned().unwrap()
}

pub fn section(entries: Vec<(&str, Variant<'static>)>) -> HashMap<String, OwnedVariant> {
    entries
        .into_iter()
        .map(|(key, value)| (key.to_string(), owned(value)))
        .collect()
}

pub fn profile(
    id: &str,
    uuid: &str,
    kind: &str,
    extra: Vec<(&str, Vec<(&str, Variant<'static>)>)>,
) -> Sections {
    let mut sections = Sections::new();
    sections.insert(
        "connection".into(),
        section(vec![
            ("id", Variant::from(id.to_string())),
            ("uuid", Variant::from(uuid.to_string())),
            ("type", Variant::from(kind.to_string())),
        ]),
    );
    for (name, entries) in extra {
        sections.insert(name.to_string(), section(entries));
    }
    sections
}

fn clone_sections(sections: &Sections) -> Sections {
    sections
        .iter()
        .map(|(name, section)| {
            (
                name.clone(),
                section
                    .iter()
                    .map(|(key, value)| (key.clone(), value.try_clone().unwrap()))
                    .collect(),
            )
        })
        .collect()
}

/// A saved profile in the fake.
pub struct Saved {
    pub path: String,
    pub sections: Sections,
}

#[derive(Default)]
pub struct World {
    pub profiles: Vec<Saved>,
    pub next: u32,
    /// Profiles by uuid whose activation fails: device reason, active reason.
    pub failing: HashMap<String, (u32, u32)>,
    pub deleted: Vec<String>,
}

pub struct Nm {
    pub bus: PrivateBus,
    pub fake: Fake,
    pub world: Arc<Mutex<World>>,
}

impl Nm {
    pub fn bus(&self) -> Bus {
        self.bus.bus()
    }
}

pub fn text(sections: &Sections, section: &str, key: &str) -> String {
    sections
        .get(section)
        .and_then(|section| section.get(key))
        .and_then(|value| value.downcast_ref::<&str>().ok())
        .unwrap_or_default()
        .to_string()
}

fn add_profile(fake: &Fake, world: &Arc<Mutex<World>>, sections: Sections) -> String {
    let mut world = world.lock().unwrap();
    world.next += 1;
    let path = format!("{SETTINGS}/{}", world.next);
    fake.interface(&path, CONNECTION);
    world.profiles.push(Saved {
        path: path.clone(),
        sections,
    });
    path
}

pub fn start() -> Nm {
    let bus = PrivateBus::start();
    let fake = Fake::start(&bus.bus(), Some(NM));
    let world = Arc::new(Mutex::new(World::default()));

    fake.set(ROOT, NM, "State", 70u32);
    fake.set(ROOT, NM, "Connectivity", 4u32);
    fake.set(ROOT, NM, "WirelessEnabled", true);
    fake.set(ROOT, NM, "WirelessHardwareEnabled", true);
    fake.set(ROOT, NM, "WwanEnabled", false);
    fake.set(ROOT, NM, "WwanHardwareEnabled", true);
    fake.set(ROOT, NM, "RadioFlags", 1u32);
    fake.set(ROOT, NM, "ActiveConnections", array_of("o", vec![]));

    // Devices: wired, Wi-Fi, loopback.
    let device = |index: u32, name: &str, kind: u32, state: u32| {
        let path = format!("{ROOT}/Devices/{index}");
        let iface = "org.freedesktop.NetworkManager.Device";
        fake.set(&path, iface, "Interface", name.to_string());
        fake.set(&path, iface, "DeviceType", kind);
        fake.set(&path, iface, "State", state);
        fake.set(&path, iface, "ActiveConnection", object_path("/"));
        fake.set(&path, iface, "Ip4Config", object_path("/"));
        fake.set(&path, iface, "Ip6Config", object_path("/"));
        fake.set(&path, iface, "Mtu", 1500u32);
        fake.set(&path, iface, "HwAddress", "3C:52:82:11:9A:F0".to_string());
        path
    };
    let eth = device(1, "enp3s0", 1, 30);
    let wifi = device(2, "wlan0", 2, 30);
    let _lo = device(3, "lo", 14, 10);
    fake.set(
        &eth,
        "org.freedesktop.NetworkManager.Device.Wired",
        "Speed",
        1000u32,
    );
    fake.set(
        &eth,
        "org.freedesktop.NetworkManager.Device.Wired",
        "Carrier",
        true,
    );
    fake.set(
        &wifi,
        "org.freedesktop.NetworkManager.Device.Wireless",
        "ActiveAccessPoint",
        object_path("/"),
    );

    fake.method(NM, "GetAllDevices", |_, _, _: ()| {
        Ok((1..=3)
            .map(|i| OwnedObjectPath::try_from(format!("{ROOT}/Devices/{i}")).unwrap())
            .collect::<Vec<_>>())
    });
    let aps = |_: &Fake, _: &str, _: ()| -> Result<Vec<OwnedObjectPath>, (String, String)> {
        Ok((1..=3)
            .map(|i| OwnedObjectPath::try_from(format!("{ROOT}/AccessPoint/{i}")).unwrap())
            .collect())
    };
    fake.method(
        "org.freedesktop.NetworkManager.Device.Wireless",
        "GetAllAccessPoints",
        aps,
    );
    fake.method(
        "org.freedesktop.NetworkManager.Device.Wireless",
        "RequestScan",
        |_, _, _: (HashMap<String, OwnedVariant>,)| Ok(()),
    );
    fake.method(
        "org.freedesktop.NetworkManager.Device",
        "Disconnect",
        |fake, path, _: ()| {
            fake.update(
                path,
                "org.freedesktop.NetworkManager.Device",
                "State",
                30u32,
            );
            Ok(())
        },
    );

    // Settings.
    let settings_iface = "org.freedesktop.NetworkManager.Settings";
    fake.interface(SETTINGS, settings_iface);
    {
        let world = world.clone();
        fake.method(settings_iface, "ListConnections", move |_, _, _: ()| {
            Ok(world
                .lock()
                .unwrap()
                .profiles
                .iter()
                .map(|p| OwnedObjectPath::try_from(p.path.clone()).unwrap())
                .collect::<Vec<_>>())
        });
    }
    {
        let world = world.clone();
        fake.method(
            settings_iface,
            "GetConnectionByUuid",
            move |_, _, (uuid,): (String,)| {
                world
                    .lock()
                    .unwrap()
                    .profiles
                    .iter()
                    .find(|p| text(&p.sections, "connection", "uuid") == uuid)
                    .map(|p| OwnedObjectPath::try_from(p.path.clone()).unwrap())
                    .ok_or((
                        "org.freedesktop.NetworkManager.Settings.InvalidConnection".to_string(),
                        format!("No connection with uuid {uuid}"),
                    ))
            },
        );
    }
    {
        let world = world.clone();
        fake.method(CONNECTION, "GetSettings", move |_, path, _: ()| {
            let world = world.lock().unwrap();
            world
                .profiles
                .iter()
                .find(|p| p.path == path)
                .map(|p| clone_sections(&p.sections))
                .ok_or((
                    "org.freedesktop.DBus.Error.UnknownObject".into(),
                    path.to_string(),
                ))
        });
    }
    {
        let world = world.clone();
        fake.method(
            CONNECTION,
            "GetSecrets",
            move |_, path, (name,): (String,)| {
                let world = world.lock().unwrap();
                let profile = world.profiles.iter().find(|p| p.path == path).unwrap();
                let mut out = Sections::new();
                if let Some(section) = profile.sections.get(&name) {
                    // Secrets are the `psk` and `wep-key0` keys.
                    let secrets: HashMap<String, OwnedVariant> = section
                        .iter()
                        .filter(|(key, _)| {
                            matches!(key.as_str(), "psk" | "wep-key0" | "private-key")
                        })
                        .map(|(k, v)| (k.clone(), v.try_clone().unwrap()))
                        .collect();
                    out.insert(name, secrets);
                }
                Ok(out)
            },
        );
    }
    {
        let world = world.clone();
        fake.method(CONNECTION, "Delete", move |fake, path, _: ()| {
            let mut world = world.lock().unwrap();
            world.profiles.retain(|p| p.path != path);
            world.deleted.push(path.to_string());
            fake.remove(path);
            Ok(())
        });
    }
    {
        let world = world.clone();
        fake.method(
            CONNECTION,
            "Update",
            move |_, path, (settings,): (Sections,)| {
                let mut world = world.lock().unwrap();
                if let Some(profile) = world.profiles.iter_mut().find(|p| p.path == path) {
                    profile.sections = settings;
                }
                Ok(())
            },
        );
    }
    {
        let world = world.clone();
        fake.method(
            settings_iface,
            "AddConnection",
            move |fake, _, (settings,): (Sections,)| {
                let path = add_profile(fake, &world, settings);
                Ok(OwnedObjectPath::try_from(path).unwrap())
            },
        );
    }

    // Activation.
    fn begin(fake: &Fake, world: &Arc<Mutex<World>>, profile: &str, device: &str) -> String {
        let (uuid, id) = {
            let world = world.lock().unwrap();
            let p = world.profiles.iter().find(|p| p.path == profile).unwrap();
            (
                text(&p.sections, "connection", "uuid"),
                text(&p.sections, "connection", "id"),
            )
        };
        let index = {
            let mut world = world.lock().unwrap();
            world.next += 1;
            world.next
        };
        let active = format!("{ROOT}/ActiveConnection/{index}");
        fake.set(&active, ACTIVE, "Uuid", uuid.clone());
        fake.set(&active, ACTIVE, "Id", id);
        fake.set(&active, ACTIVE, "State", 1u32);
        fake.set(
            &active,
            ACTIVE,
            "Devices",
            array_of("o", vec![object_path(device)]),
        );
        let mut all = vec![object_path(&active)];
        if let Some(existing) = fake.value(ROOT, NM, "ActiveConnections") {
            if let Ok(paths) = Vec::<OwnedObjectPath>::try_from(existing) {
                all.extend(paths.iter().map(|p| object_path(p.as_str())));
            }
        }
        fake.update(ROOT, NM, "ActiveConnections", array_of("o", all));
        let failure = world.lock().unwrap().failing.get(&uuid).copied();
        let fake = fake.clone();
        let device = device.to_string();
        let active_path = active.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(60));
            match failure {
                Some((u32::MAX, _)) => {}
                None => {
                    fake.update(
                        &device,
                        "org.freedesktop.NetworkManager.Device",
                        "ActiveConnection",
                        object_path(&active_path),
                    );
                    fake.update(
                        &device,
                        "org.freedesktop.NetworkManager.Device",
                        "State",
                        100u32,
                    );
                    fake.update(&active_path, ACTIVE, "State", 2u32);
                    fake.emit(&active_path, ACTIVE, "StateChanged", &(2u32, 1u32));
                }
                Some((device_reason, active_reason)) => {
                    fake.emit(
                        &device,
                        "org.freedesktop.NetworkManager.Device",
                        "StateChanged",
                        &(120u32, 60u32, device_reason),
                    );
                    fake.update(&active_path, ACTIVE, "State", 4u32);
                    fake.emit(&active_path, ACTIVE, "StateChanged", &(4u32, active_reason));
                }
            }
        });
        active
    }
    {
        let world = world.clone();
        fake.method(
            NM,
            "ActivateConnection",
            move |fake, _, (profile, device, _): (OwnedObjectPath, OwnedObjectPath, OwnedObjectPath)| {
                let device = if device.as_str() == "/" {
                    format!("{ROOT}/Devices/2")
                } else {
                    device.to_string()
                };
                Ok(OwnedObjectPath::try_from(begin(fake, &world, profile.as_str(), &device)).unwrap())
            },
        );
    }
    {
        let world = world.clone();
        fake.method(
            NM,
            "AddAndActivateConnection",
            move |fake, _, (settings, device, _): (Sections, OwnedObjectPath, OwnedObjectPath)| {
                let profile = add_profile(fake, &world, settings);
                let active = begin(fake, &world, &profile, device.as_str());
                Ok((
                    OwnedObjectPath::try_from(profile).unwrap(),
                    OwnedObjectPath::try_from(active).unwrap(),
                ))
            },
        );
    }
    {
        fake.method(
            NM,
            "DeactivateConnection",
            move |fake, _, (active,): (OwnedObjectPath,)| {
                // The connection goes away.
                fake.update(active.as_str(), ACTIVE, "State", 4u32);
                fake.update(ROOT, NM, "ActiveConnections", array_of("o", vec![]));
                fake.remove(active.as_str());
                Ok(())
            },
        );
    }

    Nm { bus, fake, world }
}

/// An access point: no WPA1 flags and no privacy flag, as every scene the tests build has; `rsn` carries the security.
pub fn access_point(
    fake: &Fake,
    index: u32,
    ssid: &str,
    strength: u8,
    rsn: u32,
    freq: u32,
    bssid: &str,
) {
    let path = format!("{ROOT}/AccessPoint/{index}");
    let iface = "org.freedesktop.NetworkManager.AccessPoint";
    fake.set(&path, iface, "Ssid", ssid.as_bytes().to_vec());
    fake.set(&path, iface, "Strength", strength);
    fake.set(&path, iface, "Flags", 0u32);
    fake.set(&path, iface, "WpaFlags", 0u32);
    fake.set(&path, iface, "RsnFlags", rsn);
    fake.set(&path, iface, "Frequency", freq);
    fake.set(&path, iface, "HwAddress", bssid.to_string());
    fake.set(&path, iface, "MaxBitrate", 540_000u32);
}

pub fn add_saved(nm: &Nm, sections: Sections) -> String {
    add_profile(&nm.fake, &nm.world, sections)
}

pub fn dict(entries: Vec<(&str, Variant<'static>)>) -> Variant<'static> {
    dict_sv(entries)
}
