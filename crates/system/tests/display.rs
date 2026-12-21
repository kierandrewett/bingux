//! The display backend against a fake `DisplayConfig`, and night light against
//! an in-memory GSettings.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bingux_system::ErrorKind;
use bingux_system::display::{
    ApplyMethod, Displays, Gsettings, Night, NightLight, kelvin_for_level, kelvin_level,
};
use bingux_system::testing::{Fake, PrivateBus};
use zbus::zvariant::{OwnedValue, Value};

const SERVICE: &str = "org.gnome.Mutter.DisplayConfig";
const OBJECT: &str = "/org/gnome/Mutter/DisplayConfig";

type Props = HashMap<String, OwnedValue>;
type Mode = (String, i32, i32, f64, f64, Vec<f64>, Props);
/// One logical monitor as `ApplyMonitorsConfig` receives it: x, y, scale, transform, primary, (connector, mode, props).
type Logical = (i32, i32, f64, u32, bool, Vec<(String, String, Props)>);

fn flags(entries: &[(&str, bool)]) -> Props {
    entries
        .iter()
        .map(|(key, on)| (key.to_string(), Value::from(*on).try_to_owned().unwrap()))
        .collect()
}

fn mode(id: &str, width: i32, height: i32, refresh: f64, current: bool, preferred: bool) -> Mode {
    let mut props = flags(&[]);
    if current {
        props.extend(flags(&[("is-current", true)]));
    }
    if preferred {
        props.extend(flags(&[("is-preferred", true)]));
    }
    (
        id.to_string(),
        width,
        height,
        refresh,
        1.0,
        vec![1.0, 2.0],
        props,
    )
}

fn mutter(bus: &PrivateBus, serial: u32) -> (Fake, Arc<Mutex<Vec<String>>>) {
    let fake = Fake::start(&bus.bus(), Some(SERVICE));
    let applied = Arc::new(Mutex::new(Vec::new()));
    fake.method(SERVICE, "GetCurrentState", move |_, _, _: ()| {
        let mut names = Props::new();
        names.insert(
            "display-name".into(),
            Value::from("Dell U2720Q".to_string())
                .try_to_owned()
                .unwrap(),
        );
        let first = (
            (
                "DP-1".to_string(),
                "DEL".to_string(),
                "U2720Q".to_string(),
                "serial".to_string(),
            ),
            vec![
                mode("3840x2160@60", 3840, 2160, 60.0, true, true),
                mode("1920x1080@60", 1920, 1080, 60.0, false, false),
            ],
            names,
        );
        let second = (
            (
                "eDP-1".to_string(),
                "AUO".to_string(),
                "".to_string(),
                "x".to_string(),
            ),
            vec![mode("1920x1080@144", 1920, 1080, 144.0, false, true)],
            Props::new(),
        );
        let logical = vec![(
            0i32,
            0i32,
            2.0f64,
            0u32,
            true,
            vec![(
                "DP-1".to_string(),
                "DEL".to_string(),
                "U2720Q".to_string(),
                "serial".to_string(),
            )],
            Props::new(),
        )];
        Ok((serial, vec![first, second], logical, Props::new()))
    });
    {
        let applied = applied.clone();
        fake.method(
            SERVICE,
            "ApplyMonitorsConfig",
            move |_, _, (serial_in, method, logical, _): (u32, u32, Vec<Logical>, Props)| {
                if serial_in != serial {
                    return Err((
                        "org.freedesktop.DBus.Error.AccessDenied".to_string(),
                        "The requested configuration is based on stale information".to_string(),
                    ));
                }
                let rows: Vec<String> = logical
                    .iter()
                    .map(|(x, y, scale, transform, primary, monitors)| {
                        format!(
                            "{x},{y},{scale},{transform},{primary},{}={}",
                            monitors[0].0, monitors[0].1
                        )
                    })
                    .collect();
                applied
                    .lock()
                    .unwrap()
                    .push(format!("{method}:{}", rows.join(";")));
                Ok(())
            },
        );
    }
    (fake, applied)
}

#[test]
fn the_layout_joins_monitors_with_their_logical_placement() {
    let bus = PrivateBus::start();
    let _ = mutter(&bus, 7);
    let layout = Displays::new(bus.bus()).layout().unwrap();
    assert_eq!(layout.serial, 7);
    assert_eq!(layout.monitors.len(), 2);
    let dell = &layout.monitors[0];
    assert_eq!(dell.name, "Dell U2720Q");
    assert!(dell.enabled && dell.primary);
    assert_eq!((dell.x, dell.y, dell.scale, dell.transform), (0, 0, 2.0, 0));
    assert_eq!(dell.selected().id, "3840x2160@60");
    assert_eq!(dell.extent(), (1920, 1080));
    // No display name: vendor and product.
    let panel = &layout.monitors[1];
    assert_eq!(panel.name, "AUO");
    assert!(!panel.enabled);
    // Not current, so the preferred mode is selected; scale 100% is the default.
    assert_eq!(panel.selected().id, "1920x1080@144");
    assert_eq!(panel.scale, 1.0);
}

#[test]
fn applying_sends_enabled_monitors_with_their_modes() {
    let bus = PrivateBus::start();
    let (_, applied) = mutter(&bus, 3);
    let displays = Displays::new(bus.bus());
    let mut layout = displays.layout().unwrap();
    layout.monitors[0].select_mode(1);
    layout.monitors[0].transform = 1;
    displays
        .apply(layout.serial, &layout.monitors, ApplyMethod::Temporary)
        .unwrap();
    displays
        .apply(layout.serial, &layout.monitors, ApplyMethod::Persistent)
        .unwrap();
    assert_eq!(
        *applied.lock().unwrap(),
        [
            "1:0,0,2,1,true,DP-1=1920x1080@60",
            "2:0,0,2,1,true,DP-1=1920x1080@60",
        ]
    );
}

#[test]
fn a_stale_serial_is_refused_as_denied() {
    let bus = PrivateBus::start();
    let _ = mutter(&bus, 3);
    let displays = Displays::new(bus.bus());
    let layout = displays.layout().unwrap();
    let error = displays
        .apply(2, &layout.monitors, ApplyMethod::Temporary)
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Denied);
}

#[test]
fn the_watch_fires_when_monitors_change() {
    let bus = PrivateBus::start();
    let (fake, _) = mutter(&bus, 1);
    let watch = Displays::new(bus.bus()).watch().unwrap();
    fake.emit(OBJECT, SERVICE, "MonitorsChanged", &());
    assert!(watch.wait(std::time::Duration::from_secs(5)));
}

#[test]
fn night_light_activity_comes_from_the_colour_service() {
    let bus = PrivateBus::start();
    let displays = Displays::new(bus.bus());
    assert!(!displays.night_light_active());
    let color = Fake::start(&bus.bus(), Some("org.gnome.SettingsDaemon.Color"));
    color.set(
        "/org/gnome/SettingsDaemon/Color",
        "org.gnome.SettingsDaemon.Color",
        "NightLightActive",
        true,
    );
    assert!(displays.night_light_active());
}

#[derive(Default)]
struct Memory(Mutex<HashMap<String, String>>);

impl Gsettings for Memory {
    fn get(&self, _: &str, key: &str) -> bingux_system::Result<String> {
        self.0
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or_else(|| bingux_system::Error::not_found(key))
    }
    fn set(&self, _: &str, key: &str, value: &str) -> bingux_system::Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}

#[test]
fn night_light_reads_and_writes_its_keys() {
    let memory = Memory::default();
    let light = NightLight::new(&memory);
    assert_eq!(light.read().unwrap_err().kind, ErrorKind::NotFound);
    for (key, value) in [
        ("night-light-enabled", "true"),
        ("night-light-temperature", "uint32 3700"),
        ("night-light-schedule-automatic", "false"),
        ("night-light-schedule-from", "20.0"),
        ("night-light-schedule-to", "6.5"),
    ] {
        memory.set("", key, value).unwrap();
    }
    assert_eq!(
        light.read().unwrap(),
        Night {
            enabled: true,
            kelvin: 3700,
            automatic: false,
            from: 20.0,
            to: 6.5
        }
    );
    light.set_enabled(false).unwrap();
    light.set_temperature(2500).unwrap();
    light.set_automatic(true).unwrap();
    light.set_hour(true, 18.0).unwrap();
    light.set_hour(false, 7.0).unwrap();
    let night = light.read().unwrap();
    assert_eq!(
        night,
        Night {
            enabled: false,
            kelvin: 2500,
            automatic: true,
            from: 18.0,
            to: 7.0
        }
    );
    assert_eq!(memory.get("", "night-light-schedule-from").unwrap(), "18.0");
    memory
        .set("", "night-light-temperature", "garbage")
        .unwrap();
    assert_eq!(light.read().unwrap_err().kind, ErrorKind::Invalid);
}

#[test]
fn the_temperature_slider_maps_both_ways() {
    assert_eq!(kelvin_level(1700), 0.0);
    assert_eq!(kelvin_level(4700), 100.0);
    assert_eq!(kelvin_level(9000), 100.0);
    assert_eq!(kelvin_for_level(50.0), 3200);
    assert_eq!(kelvin_for_level(-5.0), 1700);
}
