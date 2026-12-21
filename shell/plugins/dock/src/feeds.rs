//! The two feeds of the tiles' badges: the notification history the notifications plugin keeps, and the audio meter's streams.
//!
//! The history is `$XDG_STATE_HOME/bingux/notifications/history.json` (`{"version": 1, "entries": [{"appName", "desktopEntry", ...}]}`),
//! written whole and atomically on every change, so the dock reads it again when its stamp changes. The meter is a program
//! (`bingux-audio-meter`, or what `BINGUX_AUDIO_METER` names) that prints one JSON array of the playing streams per change
//! (`DockActivity.qml`); it is started again three seconds after it exits.

use std::path::PathBuf;

use crate::matching::{Notification, Stream};

/// Where the notification history is.
pub fn history_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|value| !value.is_empty())
                .map(|home| PathBuf::from(home).join(".local").join("state"))
        })?;
    Some(base.join("bingux").join("notifications").join("history.json"))
}

/// The notifications a history file holds, as far as matching them to a tile goes. A file that is not a history is no
/// notifications.
pub fn parse_history(text: &str) -> Vec<Notification> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    let text_of = |entry: &serde_json::Value, key: &str| {
        entry
            .get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    value
        .get("entries")
        .and_then(serde_json::Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .map(|entry| Notification {
                    desktop_entry: text_of(entry, "desktopEntry"),
                    app_name: text_of(entry, "appName"),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The streams a line of the meter's output lists: each `{"id", "properties": {"application.id", ...}}`.
pub fn parse_streams(line: &str) -> Option<Vec<Stream>> {
    let value: serde_json::Value = serde_json::from_str(line).ok()?;
    let streams = value.as_array()?;
    Some(
        streams
            .iter()
            .map(|stream| {
                let property = |key: &str| {
                    stream
                        .get("properties")
                        .and_then(|properties| properties.get(key))
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned()
                };
                let first = |names: &[&str]| {
                    names
                        .iter()
                        .map(|name| property(name))
                        .find(|value| !value.is_empty())
                        .unwrap_or_default()
                };
                Stream {
                    desktop_id: first(&["application.id", "application.desktop"]),
                    binary: property("application.process.binary"),
                    name: first(&["application.name", "node.name"]),
                }
            })
            .collect(),
    )
}

/// The command that starts the meter.
pub fn meter_command(env: &dyn Fn(&str) -> Option<String>) -> String {
    env("BINGUX_AUDIO_METER")
        .filter(|program| !program.is_empty())
        .unwrap_or_else(|| "bingux-audio-meter".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_history_gives_each_entrys_desktop_entry_and_app_name() {
        let text = r#"{"version":1,"entries":[
            {"key":"a","appName":"Mail","desktopEntry":"org.example.Mail","summary":"x"},
            {"key":"b","appName":"Old sender"}]}"#;
        assert_eq!(
            parse_history(text),
            [
                Notification {
                    desktop_entry: "org.example.Mail".into(),
                    app_name: "Mail".into()
                },
                Notification {
                    desktop_entry: String::new(),
                    app_name: "Old sender".into()
                }
            ]
        );
        assert!(parse_history("not json").is_empty());
        assert!(parse_history("{}").is_empty());
    }

    #[test]
    fn a_meter_line_gives_the_streams_by_the_names_matching_uses() {
        let line = r#"[{"id":7,"properties":{"application.id":"","application.desktop":"player.desktop","application.process.binary":"/usr/bin/player","application.name":"","node.name":"output.player"}}]"#;
        assert_eq!(
            parse_streams(line),
            Some(vec![Stream {
                desktop_id: "player.desktop".into(),
                binary: "/usr/bin/player".into(),
                name: "output.player".into()
            }])
        );
        assert_eq!(parse_streams("[]"), Some(Vec::new()));
        assert_eq!(parse_streams("{}"), None);
    }

    #[test]
    fn the_meter_is_the_one_the_environment_names_else_the_default() {
        assert_eq!(meter_command(&|_| None), "bingux-audio-meter");
        assert_eq!(
            meter_command(&|name| (name == "BINGUX_AUDIO_METER").then(|| "/x/meter".to_owned())),
            "/x/meter"
        );
    }
}
