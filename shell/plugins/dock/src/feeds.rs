//! The two feeds of the tiles' badges: the notifications plugin's per-app export, and the audio meter's streams.
//!
//! The notifications plugin exports [`APPS_EXPORT`], which answers one JSON text with how many notifications each sender has and
//! the newest few of them, and emits [`CHANGED_EVENT`] whenever the answer changes (`design/shell.md`, "Notifications"); the dock
//! asks once when it starts and again on each event. The meter is a program (`bingux-audio-meter`, or what `BINGUX_AUDIO_METER`
//! names) that prints one JSON array of the playing streams per change (`DockActivity.qml`); it is started again three seconds
//! after it exits.

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bingux_shell_host::{Stop, Worker};
use gnoblin::{LogLevel, Poster};

use crate::matching::{Card, Notification, Stream};

/// How long the meter is left alone after it ends before it is started again.
const RESTART: Duration = Duration::from_secs(3);

/// The export of the notifications plugin that answers the per-sender counts and newest cards.
pub const APPS_EXPORT: &str = "bingux.notifications.apps";
/// The export that dismisses a card (its id), as the card's close button does.
pub const DISMISS_EXPORT: &str = "bingux.notifications.dismiss";
/// The export that clicks a card or presses one of its buttons (its id, and the button's key or `default`).
pub const INVOKE_EXPORT: &str = "bingux.notifications.invoke";
/// The event the notifications plugin emits when the answer of [`APPS_EXPORT`] has changed.
pub const CHANGED_EVENT: &str = "bingux.notifications.changed";
/// How many cards of a sender the dock reads at most.
pub const CARDS_PER_SENDER: usize = 5;

/// The senders an answer of [`APPS_EXPORT`] lists: `{"version": 1, "groups": [{"desktop_entry", "app_name", "unread", "latest":
/// [{"id", "summary", "body", "icon", "time_ms"}]}]}`. Keys it does not know are ignored; text that is not an answer is no
/// notifications.
pub fn parse_apps(text: &str) -> Vec<Notification> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    let text_of = |item: &serde_json::Value, key: &str| {
        item.get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let number_of = |item: &serde_json::Value, key: &str| {
        item.get(key)
            .and_then(serde_json::Value::as_i64)
            .unwrap_or_default()
    };
    value
        .get("groups")
        .and_then(serde_json::Value::as_array)
        .map(|groups| {
            groups
                .iter()
                .map(|group| Notification {
                    desktop_entry: text_of(group, "desktop_entry"),
                    app_name: text_of(group, "app_name"),
                    count: usize::try_from(number_of(group, "unread")).unwrap_or_default(),
                    latest: group
                        .get("latest")
                        .and_then(serde_json::Value::as_array)
                        .map(|cards| {
                            cards
                                .iter()
                                .take(CARDS_PER_SENDER)
                                .map(|card| Card {
                                    id: number_of(card, "id"),
                                    summary: text_of(card, "summary"),
                                    body: text_of(card, "body"),
                                    icon: text_of(card, "icon"),
                                    time_ms: number_of(card, "time_ms"),
                                    app_name: text_of(card, "app_name"),
                                    time: text_of(card, "time"),
                                    time_spoken: text_of(card, "time_spoken"),
                                    image: card
                                        .get("image")
                                        .and_then(serde_json::Value::as_str)
                                        .map(str::to_owned),
                                    large_image: card
                                        .get("large_image")
                                        .and_then(serde_json::Value::as_bool)
                                        .unwrap_or_default(),
                                    actions: card
                                        .get("actions")
                                        .and_then(serde_json::Value::as_array)
                                        .map(|actions| {
                                            actions
                                                .iter()
                                                .map(|action| {
                                                    (
                                                        text_of(action, "key"),
                                                        text_of(action, "label"),
                                                    )
                                                })
                                                .collect()
                                        })
                                        .unwrap_or_default(),
                                    clickable: card
                                        .get("clickable")
                                        .and_then(serde_json::Value::as_bool)
                                        .unwrap_or_default(),
                                })
                                .collect()
                        })
                        .unwrap_or_default(),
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

/// One run of the meter: each list it prints goes to `update` until it ends or `stop` is set. `child` holds the running child so
/// that the worker's wake-up can kill it, which ends the blocking read.
fn run_meter(
    program: &str,
    update: &dyn Fn(Vec<Stream>),
    child: &Mutex<Option<Child>>,
    stop: &Stop,
) -> std::io::Result<()> {
    let mut started = Command::new(program)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .stdin(Stdio::null())
        .spawn()?;
    let output = started.stdout.take();
    {
        let mut slot = child.lock().unwrap_or_else(PoisonError::into_inner);
        if stop.is_set() {
            let _ = started.kill();
        }
        *slot = Some(started);
    }
    if let Some(output) = output {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            if let Some(streams) = parse_streams(&line) {
                update(streams);
            }
        }
    }
    let ended = child.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some(mut ended) = ended {
        let _ = ended.wait();
    }
    Ok(())
}

/// Starts the thread that keeps the meter running. Each list is handed to `update` on the plugin's thread, and an empty list
/// follows the end of the meter. Dropping the [`Worker`] kills the meter and joins the thread.
///
/// The meter stays a child program and only its blocking read is a thread (`design/surfaces/dock.md`, "The audio meter").
///
/// # Errors
///
/// The thread could not be started.
pub fn start_meter(poster: Poster, update: fn(Vec<Stream>)) -> std::io::Result<Worker> {
    let child: Arc<Mutex<Option<Child>>> = Arc::default();
    let killer = Arc::clone(&child);
    Worker::spawn(
        "dock-audio",
        move || {
            if let Some(running) = killer
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_mut()
            {
                let _ = running.kill();
            }
        },
        move |stop| {
            let program = meter_command(&|name| std::env::var(name).ok());
            let mut reported = false;
            while !stop.is_set() {
                let each = poster.clone();
                let result = run_meter(
                    &program,
                    &move |streams| {
                        let _ = each.post(move |_| update(streams));
                    },
                    &child,
                    stop,
                );
                if let Err(error) = result
                    && !std::mem::replace(&mut reported, true)
                {
                    poster.log_at(
                        LogLevel::Warn,
                        &format!("dock: {program} did not start, so no tile shows sound: {error}"),
                    );
                }
                if stop.is_set() {
                    break;
                }
                let _ = poster.post(move |_| update(Vec::new()));
                if stop.sleep(RESTART) {
                    break;
                }
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_per_app_export_gives_each_sender_its_count_and_newest_cards() {
        let text = r#"{"version":1,"groups":[
            {"desktop_entry":"org.example.Mail","app_name":"Mail","unread":3,"extra":1,
             "latest":[{"id":41,"summary":"Re: lunch","body":"Sure","icon":"mail","time_ms":1700,
              "app_name":"Mail","time":"13:06","time_spoken":"Sat 20 Dec, 13:06","image":"/tmp/a.png","large_image":true,
              "actions":[{"key":"reply","label":"Reply"}],"clickable":true}]},
            {"app_name":"Old sender","unread":1,"latest":[]}]}"#;
        assert_eq!(
            parse_apps(text),
            [
                Notification {
                    desktop_entry: "org.example.Mail".into(),
                    app_name: "Mail".into(),
                    count: 3,
                    latest: vec![Card {
                        id: 41,
                        summary: "Re: lunch".into(),
                        body: "Sure".into(),
                        icon: "mail".into(),
                        time_ms: 1700,
                        app_name: "Mail".into(),
                        time: "13:06".into(),
                        time_spoken: "Sat 20 Dec, 13:06".into(),
                        image: Some("/tmp/a.png".into()),
                        large_image: true,
                        actions: vec![("reply".into(), "Reply".into())],
                        clickable: true,
                    }]
                },
                Notification {
                    desktop_entry: String::new(),
                    app_name: "Old sender".into(),
                    count: 1,
                    latest: Vec::new()
                }
            ]
        );
        assert!(parse_apps("not json").is_empty());
        assert!(parse_apps("{}").is_empty());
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
