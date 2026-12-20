//! The brightness backend: a fake backlight directory and a fake logind.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use bingux_system::ErrorKind;
use bingux_system::brightness::Brightness;
use bingux_system::testing::{Fake, PrivateBus};

fn backlight(dir: &std::path::Path, name: &str, kind: &str, value: u32, max: u32) {
    let path = dir.join(name);
    std::fs::create_dir_all(&path).unwrap();
    std::fs::write(path.join("type"), kind).unwrap();
    std::fs::write(path.join("brightness"), value.to_string()).unwrap();
    std::fs::write(path.join("max_brightness"), max.to_string()).unwrap();
}

fn class(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("bingux-bl-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn the_kernels_preferred_backlight_is_read() {
    let dir = class("pick");
    backlight(&dir, "intel_backlight", "raw", 100, 400);
    backlight(&dir, "acpi_video0", "firmware", 5, 10);
    let backlight = Brightness::read_only(&dir).backlight().unwrap();
    assert_eq!(backlight.name, "acpi_video0");
    assert_eq!(backlight.fraction(), 0.5);
    assert!(
        Brightness::read_only(dir.join("none"))
            .backlight()
            .is_none()
    );
}

#[test]
fn setting_goes_through_logind_and_never_reaches_black() {
    let dir = class("set");
    backlight(&dir, "intel_backlight", "raw", 100, 400);
    let bus = PrivateBus::start();
    let logind = Fake::start(&bus.bus(), Some("org.freedesktop.login1"));
    let calls = Arc::new(Mutex::new(Vec::new()));
    {
        let calls = calls.clone();
        logind.method(
            "org.freedesktop.login1.Session",
            "SetBrightness",
            move |_, path, (subsystem, name, value): (String, String, u32)| {
                calls
                    .lock()
                    .unwrap()
                    .push((path.to_string(), subsystem, name, value));
                Ok(())
            },
        );
    }
    let brightness = Brightness::new(bus.bus(), &dir);
    brightness.set_fraction(0.5).unwrap();
    brightness.set_fraction(0.0).unwrap();
    brightness.set_fraction(7.0).unwrap();
    let session = "/org/freedesktop/login1/session/auto".to_string();
    let call = |value| {
        (
            session.clone(),
            "backlight".to_string(),
            "intel_backlight".to_string(),
            value,
        )
    };
    assert_eq!(*calls.lock().unwrap(), [call(200), call(1), call(400)]);
}

#[test]
fn a_computer_without_a_backlight_cannot_set_one() {
    let dir = class("none");
    let bus = PrivateBus::start();
    let error = Brightness::new(bus.bus(), &dir)
        .set_fraction(0.5)
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Unavailable);
    backlight(&dir, "x", "raw", 1, 10);
    let error = Brightness::read_only(&dir).set_fraction(0.5).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Unavailable);
}

#[test]
fn the_watch_fires_when_the_level_changes() {
    let dir = class("watch");
    backlight(&dir, "intel_backlight", "raw", 100, 400);
    let watch = Brightness::read_only(&dir).watch();
    assert!(!watch.wait(Duration::from_millis(600)));
    std::fs::write(dir.join("intel_backlight/brightness"), "300").unwrap();
    assert!(watch.wait(Duration::from_secs(3)));
}
