//! The switcher's preferences: `bingux/switcher.json` in the config directory (`WindowSwitcher.qml:450-467`).
//!
//! The file has two keys, `enabled` (a boolean, true by default) and `showDelay` (a whole number of milliseconds from 0 to 500,
//! 0 by default). Any other key, or a value of the wrong kind, makes the whole file invalid: the plugin keeps the preferences it
//! had and says why in the log.

use std::path::PathBuf;
use std::time::SystemTime;

/// What the file says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Prefs {
    /// Whether the chords open the switcher.
    pub enabled: bool,
    /// How long after the first chord the strip appears, in milliseconds: a tap shorter than this switches with no strip.
    pub show_delay_ms: u32,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            enabled: true,
            show_delay_ms: 0,
        }
    }
}

/// The longest `showDelay`.
pub const MOST_DELAY_MS: i64 = 500;

/// Reads the text of the file. The error says what is wrong with it.
pub fn parse(text: &str) -> Result<Prefs, String> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|error| format!("it is not JSON: {error}"))?;
    let Some(object) = value.as_object() else {
        return Err("it is not an object".to_owned());
    };
    let mut prefs = Prefs::default();
    for (key, value) in object {
        match key.as_str() {
            "enabled" => {
                prefs.enabled = value
                    .as_bool()
                    .ok_or_else(|| "`enabled` is not true or false".to_owned())?;
            }
            "showDelay" => {
                let delay = value
                    .as_i64()
                    .filter(|delay| (0..=MOST_DELAY_MS).contains(delay))
                    .ok_or_else(|| {
                        format!("`showDelay` is not a whole number from 0 to {MOST_DELAY_MS}")
                    })?;
                prefs.show_delay_ms = delay as u32;
            }
            other => return Err(format!("`{other}` is not a setting")),
        }
    }
    Ok(prefs)
}

/// The file: `$XDG_CONFIG_HOME/bingux/switcher.json`, else `~/.config/bingux/switcher.json`.
pub fn path() -> Option<PathBuf> {
    let var = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let base = var("XDG_CONFIG_HOME").or_else(|| var("HOME").map(|home| home.join(".config")))?;
    Some(base.join("bingux").join("switcher.json"))
}

/// Watches the file by its time and size.
#[derive(Debug, Default)]
pub struct Watch {
    seen: Option<(SystemTime, u64)>,
    first: bool,
}

impl Watch {
    pub fn new() -> Self {
        Self {
            seen: None,
            first: true,
        }
    }

    /// The text of the file when it changed since the last call (the first call counts), `None` when it did not. A missing file
    /// is the defaults, as the QML takes it: it reads as the empty object once and again when it comes back.
    pub fn changed(&mut self, path: &std::path::Path) -> Option<String> {
        let stamp = std::fs::metadata(path)
            .ok()
            .and_then(|meta| Some((meta.modified().ok()?, meta.len())));
        if stamp == self.seen && !self.first {
            return None;
        }
        self.first = false;
        self.seen = stamp;
        Some(match stamp {
            Some(_) => std::fs::read_to_string(path).unwrap_or_else(|_| "{}".to_owned()),
            None => "{}".to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_object_is_the_defaults() {
        assert_eq!(parse("{}"), Ok(Prefs::default()));
    }

    #[test]
    fn both_settings_are_read() {
        assert_eq!(
            parse(r#"{"enabled": false, "showDelay": 120}"#),
            Ok(Prefs {
                enabled: false,
                show_delay_ms: 120
            })
        );
    }

    #[test]
    fn an_unknown_key_rejects_the_file() {
        assert!(parse(r#"{"enabled": true, "speed": 3}"#).is_err());
    }

    #[test]
    fn a_wrong_kind_or_range_rejects_the_file() {
        for text in [
            r#"{"enabled": "yes"}"#,
            r#"{"showDelay": 501}"#,
            r#"{"showDelay": -1}"#,
            r#"{"showDelay": 1.5}"#,
            r#"[]"#,
            "nonsense",
        ] {
            assert!(parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn the_watch_reports_the_first_look_and_then_only_changes() {
        let dir =
            std::env::temp_dir().join(format!("bingux-switcher-prefs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("switcher.json");
        let mut watch = Watch::new();
        assert_eq!(watch.changed(&file).as_deref(), Some("{}"));
        assert_eq!(watch.changed(&file), None);
        std::fs::write(&file, r#"{"enabled": false}"#).unwrap();
        assert_eq!(
            watch.changed(&file).as_deref(),
            Some(r#"{"enabled": false}"#)
        );
        assert_eq!(watch.changed(&file), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
