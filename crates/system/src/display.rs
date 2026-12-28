//! Displays: the monitor layout Mutter's `DisplayConfig` service holds (Gnoblin
//! serves the same interface), applying a layout, and night light.

use std::collections::HashMap;

use zbus::{OwnedVariant, Variant};

use crate::{Bus, Error, ErrorKind, Result, SignalRule, Watch};

const SERVICE: &str = "org.gnome.Mutter.DisplayConfig";
const OBJECT: &str = "/org/gnome/Mutter/DisplayConfig";
const COLOR_SERVICE: &str = "org.gnome.SettingsDaemon.Color";
const COLOR_OBJECT: &str = "/org/gnome/SettingsDaemon/Color";

pub const SCALE_EPSILON: f64 = 1e-3;

/// One mode a monitor offers.
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Mode {
    pub id: String,
    pub width: u32,
    pub height: u32,
    pub refresh: f64,
    pub scales: Vec<f64>,
    pub preferred: bool,
}

impl Mode {
    /// The scale a mode starts at: 100% when it is supported, else the first.
    pub fn default_scale(&self) -> f64 {
        self.scales
            .iter()
            .copied()
            .find(|scale| (scale - 1.0).abs() < SCALE_EPSILON)
            .or_else(|| self.scales.first().copied())
            .unwrap_or(1.0)
    }
}

/// A monitor and its draft settings. Edits change these fields; applying
/// sends them to the display server.
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Monitor {
    pub connector: String,
    pub name: String,
    pub modes: Vec<Mode>,
    /// Index into `modes` of the mode to apply.
    pub mode: usize,
    pub enabled: bool,
    pub primary: bool,
    pub x: i32,
    pub y: i32,
    pub scale: f64,
    pub transform: u32,
}

impl Monitor {
    pub fn selected(&self) -> &Mode {
        &self.modes[self.mode]
    }

    /// Logical size in pixels after scale and rotation.
    pub fn extent(&self) -> (i32, i32) {
        let mode = self.selected();
        let width = (f64::from(mode.width) / self.scale).round() as i32;
        let height = (f64::from(mode.height) / self.scale).round() as i32;
        if self.transform % 2 == 1 {
            (height, width)
        } else {
            (width, height)
        }
    }

    /// The best mode among `candidates`: same refresh rate if possible, then
    /// the preferred mode, then the fastest.
    pub fn best_mode(&self, candidates: &[usize]) -> Option<usize> {
        let refresh = self.selected().refresh;
        candidates
            .iter()
            .copied()
            .find(|&index| (self.modes[index].refresh - refresh).abs() < 0.01)
            .or_else(|| {
                candidates
                    .iter()
                    .copied()
                    .find(|&index| self.modes[index].preferred)
            })
            .or_else(|| {
                candidates
                    .iter()
                    .copied()
                    .max_by(|&a, &b| self.modes[a].refresh.total_cmp(&self.modes[b].refresh))
            })
    }

    pub fn select_mode(&mut self, index: usize) {
        self.mode = index;
        let scale = self.scale;
        if !self.modes[index]
            .scales
            .iter()
            .any(|supported| (supported - scale).abs() < SCALE_EPSILON)
        {
            self.scale = self.modes[index].default_scale();
        }
    }
}

/// The serial of a layout and its monitors. A write must carry the serial it
/// read; a layout that changed meanwhile is refused.
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Layout {
    pub serial: u32,
    pub monitors: Vec<Monitor>,
}

/// How long an applied layout holds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ApplyMethod {
    /// Until the next change: a trial.
    Temporary,
    /// Saved for next time.
    Persistent,
}

type MonitorSpec = (String, String, String, String);
type ModeRow = (
    String,
    i32,
    i32,
    f64,
    f64,
    Vec<f64>,
    HashMap<String, OwnedVariant>,
);
type MonitorRow = (MonitorSpec, Vec<ModeRow>, HashMap<String, OwnedVariant>);
type LogicalRow = (
    i32,
    i32,
    f64,
    u32,
    bool,
    Vec<MonitorSpec>,
    HashMap<String, OwnedVariant>,
);
type State = (
    u32,
    Vec<MonitorRow>,
    Vec<LogicalRow>,
    HashMap<String, OwnedVariant>,
);

/// One physical monitor of a logical monitor in an `ApplyMonitorsConfig` call: connector, mode id, properties.
type ApplyMonitor<'a> = (String, String, HashMap<String, Variant<'a>>);
/// One logical monitor in an `ApplyMonitorsConfig` call: x, y, scale, transform, primary, its physical monitors.
type ApplyLogical<'a> = (i32, i32, f64, u32, bool, Vec<ApplyMonitor<'a>>);

fn flag(props: &HashMap<String, OwnedVariant>, key: &str) -> bool {
    props
        .get(key)
        .and_then(|value| value.downcast_ref::<bool>().ok())
        .unwrap_or(false)
}

#[derive(Clone, Debug)]
pub struct Displays {
    bus: Bus,
}

impl Displays {
    /// The display service of the desktop session.
    pub fn session() -> Result<Self> {
        Ok(Self::new(Bus::session()?))
    }

    pub fn new(bus: Bus) -> Self {
        Self { bus }
    }

    /// Fires when monitors are plugged, unplugged or rearranged.
    pub fn watch(&self) -> Result<Watch> {
        self.bus.watch(&[SignalRule::path(
            SERVICE,
            OBJECT,
            "org.gnome.Mutter.DisplayConfig",
        )])
    }

    /// The serial and the current layout, read fresh so a write never uses a
    /// stale serial.
    pub fn layout(&self) -> Result<Layout> {
        let (serial, monitors, logical, _): State =
            self.bus
                .call(SERVICE, OBJECT, SERVICE, "GetCurrentState", &())?;
        let mut monitors = monitors
            .into_iter()
            .map(read_monitor)
            .collect::<Result<Vec<_>>>()?;
        for (x, y, scale, transform, primary, members, _) in logical {
            let connector = members
                .first()
                .map(|spec| spec.0.clone())
                .ok_or_else(|| Error::invalid("logical monitor has no connector"))?;
            let monitor = monitors
                .iter_mut()
                .find(|monitor| monitor.connector == connector)
                .ok_or_else(|| {
                    Error::invalid(format!(
                        "logical monitor {connector} is not in the monitor list"
                    ))
                })?;
            monitor.enabled = true;
            monitor.x = x;
            monitor.y = y;
            monitor.scale = scale;
            monitor.transform = transform;
            monitor.primary = primary;
        }
        Ok(Layout { serial, monitors })
    }

    /// Apply `monitors` (the enabled ones; each logical monitor carries one
    /// physical monitor) against `serial`. A layout that changed since the
    /// serial was read is refused with [`ErrorKind::Denied`].
    pub fn apply(&self, serial: u32, monitors: &[Monitor], method: ApplyMethod) -> Result<()> {
        let logical: Vec<ApplyLogical<'_>> = monitors
            .iter()
            .filter(|monitor| monitor.enabled)
            .map(|monitor| {
                (
                    monitor.x,
                    monitor.y,
                    monitor.scale,
                    monitor.transform,
                    monitor.primary,
                    vec![(
                        monitor.connector.clone(),
                        monitor.selected().id.clone(),
                        HashMap::new(),
                    )],
                )
            })
            .collect();
        let method = match method {
            ApplyMethod::Temporary => 1u32,
            ApplyMethod::Persistent => 2u32,
        };
        let properties: HashMap<String, Variant<'_>> = HashMap::new();
        self.bus.call_unit(
            SERVICE,
            OBJECT,
            SERVICE,
            "ApplyMonitorsConfig",
            &(serial, method, logical, properties),
        )
    }

    /// Whether the night light is shifting the colours now. `false` when the
    /// colour service is not running.
    pub fn night_light_active(&self) -> bool {
        self.bus
            .get_property::<bool>(
                COLOR_SERVICE,
                COLOR_OBJECT,
                COLOR_SERVICE,
                "NightLightActive",
            )
            .unwrap_or(false)
    }
}

fn read_monitor(row: MonitorRow) -> Result<Monitor> {
    let ((connector, vendor, product, _serial), modes, props) = row;
    let display_name = props
        .get("display-name")
        .and_then(|value| value.downcast_ref::<&str>().ok())
        .filter(|name| !name.is_empty())
        .map(str::to_string);
    let name = display_name
        .or_else(|| {
            let vendor_product = [vendor.as_str(), product.as_str()]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            (!vendor_product.is_empty()).then_some(vendor_product)
        })
        .unwrap_or_else(|| connector.clone());
    let mut current = None;
    let mut list = Vec::new();
    for (index, (id, width, height, refresh, _preferred_scale, scales, mode_props)) in
        modes.into_iter().enumerate()
    {
        if flag(&mode_props, "is-current") {
            current = Some(index);
        }
        list.push(Mode {
            id,
            width: width.max(0) as u32,
            height: height.max(0) as u32,
            refresh,
            scales,
            preferred: flag(&mode_props, "is-preferred"),
        });
    }
    if list.is_empty() {
        return Err(Error::invalid(format!("monitor {connector} has no modes")));
    }
    let selected = current
        .or_else(|| list.iter().position(|mode| mode.preferred))
        .unwrap_or(0);
    let scale = list[selected].default_scale();
    Ok(Monitor {
        connector,
        name,
        modes: list,
        mode: selected,
        enabled: false,
        primary: false,
        x: 0,
        y: 0,
        scale,
        transform: 0,
    })
}

/// Reads and writes GSettings keys. The default implementation runs the
/// `gsettings` program; a caller with its own way of running commands (a
/// harness that must not touch the real settings) implements it.
pub trait Gsettings {
    fn get(&self, schema: &str, key: &str) -> Result<String>;
    fn set(&self, schema: &str, key: &str, value: &str) -> Result<()>;
}

/// [`Gsettings`] through the `gsettings` program.
pub struct GsettingsCli;

impl GsettingsCli {
    fn run(args: &[&str]) -> Result<String> {
        let output = std::process::Command::new("gsettings")
            .args(args)
            .stdin(std::process::Stdio::null())
            .output()?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
        } else {
            Err(Error::new(
                ErrorKind::Failed,
                String::from_utf8_lossy(&output.stderr).trim().to_string(),
            ))
        }
    }
}

impl Gsettings for GsettingsCli {
    fn get(&self, schema: &str, key: &str) -> Result<String> {
        Self::run(&["get", schema, key])
    }

    fn set(&self, schema: &str, key: &str, value: &str) -> Result<()> {
        Self::run(&["set", schema, key, value]).map(|_| ())
    }
}

pub const COLOR_SCHEMA: &str = "org.gnome.settings-daemon.plugins.color";
pub const TEMP_MIN: u32 = 1700;
pub const TEMP_MAX: u32 = 4700;

#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Night {
    pub enabled: bool,
    pub kelvin: u32,
    /// Whether the night light follows the schedule.
    pub automatic: bool,
    /// Schedule hours, from 0 to 24.
    pub from: f64,
    pub to: f64,
}

/// Night light's settings.
pub struct NightLight<'a, G: Gsettings> {
    settings: &'a G,
}

impl<'a, G: Gsettings> NightLight<'a, G> {
    pub fn new(settings: &'a G) -> Self {
        Self { settings }
    }

    pub fn read(&self) -> Result<Night> {
        let get = |key: &str| self.settings.get(COLOR_SCHEMA, key);
        let enabled = get("night-light-enabled")?;
        let temperature = get("night-light-temperature")?;
        let automatic = get("night-light-schedule-automatic")?;
        let from = get("night-light-schedule-from")?;
        let to = get("night-light-schedule-to")?;
        let unreadable = || Error::invalid("night light settings could not be read");
        let kelvin = temperature
            .split_whitespace()
            .last()
            .and_then(|value| value.parse::<u32>().ok())
            .ok_or_else(unreadable)?;
        let hours = |text: &str| text.trim().parse::<f64>().map_err(|_| unreadable());
        Ok(Night {
            enabled: enabled.trim() == "true",
            kelvin,
            automatic: automatic.trim() == "true",
            from: hours(&from)?,
            to: hours(&to)?,
        })
    }

    pub fn set_enabled(&self, on: bool) -> Result<()> {
        self.settings
            .set(COLOR_SCHEMA, "night-light-enabled", &on.to_string())
    }

    pub fn set_temperature(&self, kelvin: u32) -> Result<()> {
        self.settings.set(
            COLOR_SCHEMA,
            "night-light-temperature",
            &format!("uint32 {kelvin}"),
        )
    }

    pub fn set_automatic(&self, on: bool) -> Result<()> {
        self.settings.set(
            COLOR_SCHEMA,
            "night-light-schedule-automatic",
            &on.to_string(),
        )
    }

    /// Set the schedule hour `from` (else `to`), as `18.0`.
    pub fn set_hour(&self, from: bool, hours: f64) -> Result<()> {
        let key = if from {
            "night-light-schedule-from"
        } else {
            "night-light-schedule-to"
        };
        self.settings.set(COLOR_SCHEMA, key, &format!("{hours:.1}"))
    }
}

/// Maps 1700..4700 K onto a slider's 0..100.
pub fn kelvin_level(kelvin: u32) -> f64 {
    f64::from(kelvin.clamp(TEMP_MIN, TEMP_MAX) - TEMP_MIN) / f64::from(TEMP_MAX - TEMP_MIN) * 100.0
}

pub fn kelvin_for_level(level: f64) -> u32 {
    let level = level.clamp(0.0, 100.0);
    TEMP_MIN + ((level / 100.0) * f64::from(TEMP_MAX - TEMP_MIN)).round() as u32
}
