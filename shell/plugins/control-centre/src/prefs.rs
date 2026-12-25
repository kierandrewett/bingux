//! The preferences the card reads and writes (`ControlCentreServices.qml:41-125`).
//!
//! Which optional tiles show is `desktop.control_centre` in `bingux.toml`. While that is not set the choice lives in
//! `controls.json` in the plugin's state directory, with only the five booleans read back, and a failed write is said.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::layout::Groups;
use crate::model::Shown;

/// What the preferences say.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Loaded {
    pub shown: Shown,
    /// `desktop.control_order`; empty for the default order.
    pub order: Vec<String>,
    /// `desktop.control_layout`: the grouping of the overview (`ControlCentreOverview.qml:33-38`).
    pub groups: Groups,
    /// `desktop.control_centre` is set, so a change is written there and not to the state file.
    pub configured: bool,
}

/// The plugin's state directory (`$XDG_STATE_HOME/bingux/control-centre`).
pub fn state_dir() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    base.join("bingux").join("control-centre")
}

fn from_json(value: &Value, base: Shown) -> Shown {
    let flag = |key: &str, alternative: &str, default: bool| {
        value
            .get(key)
            .or_else(|| value.get(alternative))
            .and_then(Value::as_bool)
            .unwrap_or(default)
    };
    Shown {
        vpn: flag("vpn", "vpn", base.vpn),
        dnd: flag("dnd", "dnd", base.dnd),
        night_light: flag("night_light", "nightLight", base.night_light),
        power: flag("power", "power", base.power),
        awake: flag("awake", "awake", base.awake),
    }
}

/// Reads the preferences: `bingux.toml` first, then the state file.
pub fn load(dir: &Path) -> Loaded {
    if let Ok(loaded) = bingux_config::load() {
        let order = loaded
            .config
            .desktop
            .control_order
            .clone()
            .unwrap_or_default();
        let groups = Groups::from_config(loaded.config.desktop.control_layout.as_ref());
        if let Some(chosen) = loaded.config.desktop.control_centre.clone() {
            return Loaded {
                shown: Shown {
                    vpn: chosen.vpn,
                    dnd: chosen.dnd,
                    night_light: chosen.night_light,
                    power: chosen.power,
                    awake: chosen.awake,
                },
                order,
                groups,
                configured: true,
            };
        }
        return Loaded {
            shown: from_file(dir),
            order,
            groups,
            configured: false,
        };
    }
    Loaded {
        shown: from_file(dir),
        order: Vec::new(),
        groups: Groups::default(),
        configured: false,
    }
}

fn from_file(dir: &Path) -> Shown {
    std::fs::read_to_string(dir.join("controls.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .map_or_else(Shown::default, |value| from_json(&value, Shown::default()))
}

/// Saves the choice where it belongs.
///
/// # Errors
///
/// "Could not save control preferences."
pub fn save(dir: &Path, configured: bool, shown: Shown) -> Result<(), String> {
    let failed = || "Could not save control preferences.".to_owned();
    if configured {
        return bingux_config::set_value(
            "desktop.control_centre",
            json!({
                "vpn": shown.vpn,
                "dnd": shown.dnd,
                "night_light": shown.night_light,
                "power": shown.power,
                "awake": shown.awake,
            }),
        )
        .map(|_| ())
        .map_err(|_| failed());
    }
    std::fs::create_dir_all(dir).map_err(|_| failed())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    let text = json!({
        "vpn": shown.vpn,
        "dnd": shown.dnd,
        "nightLight": shown.night_light,
        "power": shown.power,
        "awake": shown.awake,
    })
    .to_string();
    let temporary = dir.join("controls.json.tmp");
    std::fs::write(&temporary, text).map_err(|_| failed())?;
    std::fs::rename(&temporary, dir.join("controls.json")).map_err(|_| failed())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_state_file_round_trips_the_five_flags() {
        let dir = tempfile::tempdir().expect("a directory");
        let shown = Shown {
            vpn: false,
            dnd: true,
            night_light: true,
            power: true,
            awake: false,
        };
        save(dir.path(), false, shown).expect("saved");
        assert_eq!(from_file(dir.path()), shown);
    }

    #[test]
    fn only_booleans_are_read_back() {
        let value = json!({"vpn": "no", "dnd": false, "other": true});
        let shown = from_json(&value, Shown::default());
        assert!(shown.vpn, "a text is not a flag, so the default stands");
        assert!(!shown.dnd);
    }

    #[test]
    fn a_missing_file_gives_the_defaults() {
        let dir = tempfile::tempdir().expect("a directory");
        assert_eq!(from_file(dir.path()), Shown::default());
    }
}
