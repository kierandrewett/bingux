//! Power: the battery UPower reports, with its charge history, and the power
//! profiles service.
//!
//! The bar's battery icon comes from Gnoblin's `Power` service; this module is
//! for what Settings shows beyond it (health, history, time left) and for the
//! power mode, which Gnoblin does not cover.

use crate::{Bus, Error, Props, Result, SignalRule, Watch};
use zbus::OwnedObjectPath;

const UPOWER: &str = "org.freedesktop.UPower";
const UPOWER_ROOT: &str = "/org/freedesktop/UPower";
const UPOWER_DEVICE: &str = "org.freedesktop.UPower.Device";
/// The two names the profiles daemon has had, newest first.
const PROFILE_SERVICES: [(&str, &str); 2] = [
    (
        "org.freedesktop.UPower.PowerProfiles",
        "/org/freedesktop/UPower/PowerProfiles",
    ),
    ("net.hadess.PowerProfiles", "/net/hadess/PowerProfiles"),
];

/// `UpDeviceState`, as the word `upower -i` prints.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum BatteryState {
    Unknown,
    Charging,
    Discharging,
    Empty,
    FullyCharged,
    PendingCharge,
    PendingDischarge,
}

impl BatteryState {
    fn from_up(state: u32) -> Self {
        match state {
            1 => Self::Charging,
            2 => Self::Discharging,
            3 => Self::Empty,
            4 => Self::FullyCharged,
            5 => Self::PendingCharge,
            6 => Self::PendingDischarge,
            _ => Self::Unknown,
        }
    }

    /// `charging`, `discharging`, `empty`, `fully-charged`, `pending-charge`,
    /// `pending-discharge` or `unknown`.
    pub fn word(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Charging => "charging",
            Self::Discharging => "discharging",
            Self::Empty => "empty",
            Self::FullyCharged => "fully-charged",
            Self::PendingCharge => "pending-charge",
            Self::PendingDischarge => "pending-discharge",
        }
    }
}

#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Battery {
    /// The UPower object path, for [`Power::charge_history`].
    pub path: String,
    /// Charge in percent, 0 to 100.
    pub percentage: f64,
    pub state: BatteryState,
    /// Seconds until empty while discharging, when UPower knows.
    pub time_to_empty: Option<i64>,
    /// Seconds until full while charging, when UPower knows.
    pub time_to_full: Option<i64>,
    /// Full charge capacity against the design capacity, in percent, when
    /// UPower reports it.
    pub capacity: Option<f64>,
}

impl Battery {
    /// Charge as a fraction in `0..=1`.
    pub fn fraction(&self) -> f64 {
        (self.percentage / 100.0).clamp(0.0, 1.0)
    }
}

/// A duration as `upower -i` writes it: `45.0 seconds`, `12.5 minutes`,
/// `2.3 hours`.
pub fn duration_text(seconds: i64) -> String {
    let seconds = seconds as f64;
    if seconds < 60.0 {
        format!("{seconds:.1} seconds")
    } else if seconds < 3600.0 {
        format!("{:.1} minutes", seconds / 60.0)
    } else {
        format!("{:.1} hours", seconds / 3600.0)
    }
}

/// The power modes the profiles daemon offers, and the one in use.
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Profiles {
    /// Names such as `performance`, `balanced`, `power-saver`, in the order
    /// `powerprofilesctl list` prints them (fastest first).
    pub choices: Vec<String>,
    pub active: String,
}

#[derive(Clone, Debug)]
pub struct Power {
    bus: Bus,
}

impl Power {
    pub fn system() -> Result<Self> {
        Ok(Self::new(Bus::system()?))
    }

    pub fn new(bus: Bus) -> Self {
        Self { bus }
    }

    /// Fires when a battery or the active power mode changes.
    pub fn watch(&self) -> Result<Watch> {
        self.bus.watch(&Self::signals())
    }

    /// The signals [`Power::watch`] listens to, for a caller that follows several services with one [`Watch`].
    pub fn signals() -> Vec<SignalRule> {
        let mut rules = vec![SignalRule::service(UPOWER, UPOWER_ROOT)];
        for (service, root) in PROFILE_SERVICES {
            rules.push(SignalRule::service(service, root));
        }
        rules
    }

    /// The first laptop battery UPower lists, or `None` on a machine with
    /// none.
    pub fn battery(&self) -> Result<Option<Battery>> {
        let devices: Vec<OwnedObjectPath> =
            self.bus
                .call(UPOWER, UPOWER_ROOT, UPOWER, "EnumerateDevices", &())?;
        for path in devices {
            let path = path.to_string();
            let Ok(props) = self.bus.get_all(UPOWER, &path, UPOWER_DEVICE) else {
                continue;
            };
            // UpDeviceKind::Battery, and not a mouse's or a keyboard's.
            if props.u32("Type") != 2 || !path.contains("battery") {
                continue;
            }
            return Ok(Some(read_battery(path, &props)));
        }
        Ok(None)
    }

    /// Charge over the last day from UPower's history of `battery`, as (Unix
    /// seconds, percent). The daemon refuses the call when it keeps no history.
    pub fn charge_history(&self, battery: &Battery) -> Result<Vec<(f64, f64)>> {
        let history: Vec<(u32, f64, u32)> = self.bus.call(
            UPOWER,
            &battery.path,
            UPOWER_DEVICE,
            "GetHistory",
            &("charge", 86_400u32, 600u32),
        )?;
        Ok(history
            .into_iter()
            .map(|(time, value, _)| (f64::from(time), value))
            .collect())
    }

    fn profile_service(&self) -> Result<(&'static str, &'static str, Props)> {
        let mut last = Error::unavailable("the power profiles service is not running");
        for (service, path) in PROFILE_SERVICES {
            match self.bus.get_all(service, path, service) {
                Ok(props) => return Ok((service, path, props)),
                Err(error) => last = error,
            }
        }
        Err(last)
    }

    /// The power modes and the active one.
    pub fn profiles(&self) -> Result<Profiles> {
        let (_, _, props) = self.profile_service()?;
        let listed = props
            .get::<Vec<std::collections::HashMap<String, zbus::OwnedVariant>>>("Profiles")
            .unwrap_or_default();
        let mut choices: Vec<String> = listed
            .iter()
            .filter_map(|profile| {
                profile
                    .get("Profile")
                    .and_then(|value| value.downcast_ref::<&str>().ok())
                    .map(str::to_string)
            })
            .collect();
        // The daemon lists slowest first; `powerprofilesctl list` reverses it.
        choices.reverse();
        Ok(Profiles {
            choices,
            active: props.string("ActiveProfile"),
        })
    }

    /// Switch to the power mode `name`, one of [`Profiles::choices`].
    pub fn set_profile(&self, name: &str) -> Result<()> {
        let (service, path, _) = self.profile_service()?;
        self.bus
            .set_property(service, path, service, "ActiveProfile", name.to_string())
    }
}

fn read_battery(path: String, props: &Props) -> Battery {
    let seconds = |key: &str| props.get::<i64>(key).filter(|value| *value > 0);
    Battery {
        path,
        percentage: props.get::<f64>("Percentage").unwrap_or(0.0),
        state: BatteryState::from_up(props.u32("State")),
        time_to_empty: seconds("TimeToEmpty"),
        time_to_full: seconds("TimeToFull"),
        capacity: props
            .get::<f64>("Capacity")
            .filter(|capacity| capacity.is_finite() && *capacity > 0.0),
    }
}

/// The local offset from UTC in seconds, for a time axis.
pub fn utc_offset() -> i64 {
    // SAFETY: `localtime_r` writes only into the `tm` we pass, and `time`
    // accepts a null pointer.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut tm).is_null() {
            return 0;
        }
        tm.tm_gmtoff
    }
}
