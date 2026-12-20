//! Screen brightness: the backlight the kernel exposes in sysfs, set through
//! logind so no root is needed.
//!
//! Gnoblin has no brightness service, so the bar and the keys use this.

use std::path::PathBuf;
use std::time::Duration;

use crate::{Bus, Error, Result, Watch};

const LOGIN: &str = "org.freedesktop.login1";
const SESSION: &str = "/org/freedesktop/login1/session/auto";
const SESSION_INTERFACE: &str = "org.freedesktop.login1.Session";

/// A backlight and its level.
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Backlight {
    /// The device name, such as `intel_backlight`.
    pub name: String,
    pub value: u32,
    pub max: u32,
}

impl Backlight {
    /// The level as a fraction in `0..=1`.
    pub fn fraction(&self) -> f64 {
        if self.max == 0 {
            return 0.0;
        }
        (f64::from(self.value) / f64::from(self.max)).clamp(0.0, 1.0)
    }
}

#[derive(Clone, Debug)]
pub struct Brightness {
    bus: Option<Bus>,
    class: PathBuf,
}

impl Brightness {
    /// Reads `/sys/class/backlight` and sets through logind on the system bus.
    pub fn system() -> Result<Self> {
        Ok(Self::new(Bus::system()?, "/sys/class/backlight"))
    }

    /// Reads `class` (a directory of backlights) and sets through `bus`.
    pub fn new(bus: Bus, class: impl Into<PathBuf>) -> Self {
        Self {
            bus: Some(bus),
            class: class.into(),
        }
    }

    /// Reading only: no bus, so no setting. For a caller that never sets.
    pub fn read_only(class: impl Into<PathBuf>) -> Self {
        Self {
            bus: None,
            class: class.into(),
        }
    }

    /// The backlight to use. When there are several the kernel's own advice
    /// holds: `firmware` before `platform` before `raw`.
    pub fn backlight(&self) -> Option<Backlight> {
        let rank = |kind: &str| match kind {
            "firmware" => 0,
            "platform" => 1,
            _ => 2,
        };
        std::fs::read_dir(&self.class)
            .ok()?
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                let number = |file: &str| {
                    std::fs::read_to_string(path.join(file))
                        .ok()?
                        .trim()
                        .parse::<u32>()
                        .ok()
                };
                let max = number("max_brightness")?;
                let kind = std::fs::read_to_string(path.join("type")).unwrap_or_default();
                Some((
                    rank(kind.trim()),
                    Backlight {
                        name: entry.file_name().to_string_lossy().into_owned(),
                        value: number("brightness")?,
                        max,
                    },
                ))
            })
            .min_by(|a, b| (a.0, &a.1.name).cmp(&(b.0, &b.1.name)))
            .map(|(_, backlight)| backlight)
    }

    /// Set the level as a fraction in `0..=1`. It never goes below one step,
    /// so the screen cannot be turned black by a slider.
    pub fn set_fraction(&self, fraction: f64) -> Result<()> {
        let backlight = self
            .backlight()
            .ok_or_else(|| Error::unavailable("this computer has no backlight"))?;
        let value = (fraction.clamp(0.0, 1.0) * f64::from(backlight.max)).round() as u32;
        self.set_value(
            &backlight.name,
            value.clamp(1.min(backlight.max), backlight.max),
        )
    }

    fn set_value(&self, name: &str, value: u32) -> Result<()> {
        let bus = self
            .bus
            .as_ref()
            .ok_or_else(|| Error::unavailable("brightness is read only here"))?;
        bus.call_unit(
            LOGIN,
            SESSION,
            SESSION_INTERFACE,
            "SetBrightness",
            &("backlight", name, value),
        )
    }

    /// Fires when the level changes. The kernel gives no notification a
    /// program can wait on without privileges, so this reads the level every
    /// 250 ms on a thread of its own.
    pub fn watch(&self) -> Watch {
        let reader = self.clone();
        Watch::polling(Duration::from_millis(250), move || reader.backlight())
    }
}
