//! The metrics popup's Services page: reading `systemctl` and acting on units (`ServicesPanel.qml`).
//!
//! `systemctl list-units --type=service --all --output=json` is read on a worker thread, one run at a time, when the page opens,
//! when the scope changes and every ten seconds while the page is showing. A list that cannot be read is not an empty list: the
//! page says so and offers to try again. Start, stop and restart run `systemctl --no-ask-password ACTION -- UNITS` and the list
//! is read again when they end.

use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use serde_json::Value;

/// Which service manager is asked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    User,
    System,
}

impl Scope {
    pub fn flag(self) -> &'static str {
        match self {
            Self::User => "--user",
            Self::System => "--system",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::User => "User",
            Self::System => "System",
        }
    }
}

/// What can be done to a service.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Start,
    Stop,
    Restart,
}

impl Action {
    pub fn verb(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Restart => "restart",
        }
    }

    /// The words of the confirmation (`Started x`).
    pub fn done(self) -> &'static str {
        match self {
            Self::Start => "Started",
            Self::Stop => "Stopped",
            Self::Restart => "Restarted",
        }
    }
}

/// One service of the list: its unit, what it is for and its sub-state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unit {
    pub unit: String,
    pub description: String,
    pub state: String,
}

/// What the worker is asked.
#[derive(Debug)]
pub enum Request {
    List(Scope),
    Act {
        scope: Scope,
        action: Action,
        units: Vec<String>,
    },
}

/// What the worker found.
#[derive(Debug, PartialEq, Eq)]
pub enum Message {
    /// The list of `scope`, or `None` when it could not be read.
    Listed(Scope, Option<Vec<Unit>>),
    /// An action ended: whether it succeeded.
    Acted {
        scope: Scope,
        action: Action,
        units: Vec<String>,
        ok: bool,
    },
}

/// Reads the JSON `systemctl list-units --output=json` writes: the entries that have a unit, a description and a sub-state.
/// `None` when the text is not a list.
pub fn parse(text: &str) -> Option<Vec<Unit>> {
    let value: Value = serde_json::from_str(text).ok()?;
    let list = value.as_array()?;
    Some(
        list.iter()
            .filter_map(|service| {
                Some(Unit {
                    unit: service.get("unit")?.as_str()?.to_owned(),
                    description: service.get("description")?.as_str()?.to_owned(),
                    state: service.get("sub")?.as_str()?.to_owned(),
                })
            })
            .collect(),
    )
}

/// The colour class of a state (`stateColor`): what is up, what failed, what is changing and what is just there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Good,
    Bad,
    Busy,
    Quiet,
}

/// The tone of a process or service state letter or word (`ProcessTable.stateColor`).
pub fn tone(state: &str) -> Tone {
    match state {
        "R" | "running" | "active" | "listening" => Tone::Good,
        "Z" | "failed" => Tone::Bad,
        "D" | "T" | "t" | "activating" | "deactivating" | "start" | "start-pre" | "start-post"
        | "stop" | "stop-sigterm" | "stop-sigkill" | "auto-restart" | "reload" => Tone::Busy,
        _ => Tone::Quiet,
    }
}

/// How a state is written (`stateName`): a process's letter in words, a service's own word as it is.
pub fn state_name(state: &str) -> String {
    match state {
        "R" => "Running",
        "S" => "Sleeping",
        "D" => "Waiting",
        "T" | "t" => "Stopped",
        "Z" => "Zombie",
        "I" => "Idle",
        "" => "Unknown",
        other => {
            let mut letters = other.chars();
            return letters
                .next()
                .map(|first| first.to_uppercase().collect::<String>() + letters.as_str())
                .unwrap_or_default();
        }
    }
    .to_owned()
}

/// What the plugin holds of the worker.
pub struct Handle {
    send: Sender<Request>,
    receive: Receiver<Message>,
}

impl Handle {
    pub fn send(&self, command: Request) {
        let _ = self.send.send(command);
    }

    pub fn drain(&self) -> Vec<Message> {
        self.receive.try_iter().collect()
    }
}

/// Starts the worker thread.
pub fn start() -> Handle {
    let (send, commands) = mpsc::channel::<Request>();
    let (replies, receive) = mpsc::channel::<Message>();
    std::thread::spawn(move || {
        while let Ok(command) = commands.recv() {
            let message = match command {
                Request::List(scope) => Message::Listed(scope, list(scope)),
                Request::Act {
                    scope,
                    action,
                    units,
                } => {
                    let ok = act(scope, action, &units);
                    Message::Acted {
                        scope,
                        action,
                        units,
                        ok,
                    }
                }
            };
            if replies.send(message).is_err() {
                return;
            }
        }
    });
    Handle { send, receive }
}

fn list(scope: Scope) -> Option<Vec<Unit>> {
    let output = Command::new("timeout")
        .args(["10s", "systemctl", scope.flag()])
        .args(["list-units", "--type=service", "--all", "--output=json", "--no-pager"])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !output.stderr.iter().all(u8::is_ascii_whitespace) {
        return None;
    }
    parse(&String::from_utf8_lossy(&output.stdout))
}

fn act(scope: Scope, action: Action, units: &[String]) -> bool {
    Command::new("timeout")
        .args(["30s", "systemctl", scope.flag(), "--no-ask-password", action.verb(), "--"])
        .args(units)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// How often the list is read while the page shows.
pub const REFRESH: Duration = Duration::from_secs(10);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_without_the_three_strings_are_left_out() {
        let text = r#"[{"unit":"a.service","description":"A","sub":"running","load":"loaded"},
            {"unit":"b.service","description":"B"},{"unit":3,"description":"C","sub":"dead"}]"#;
        assert_eq!(
            parse(text),
            Some(vec![Unit {
                unit: "a.service".into(),
                description: "A".into(),
                state: "running".into()
            }])
        );
    }

    #[test]
    fn something_that_is_not_a_list_is_an_error_not_an_empty_list() {
        assert_eq!(parse("{}"), None);
        assert_eq!(parse("not json"), None);
        assert_eq!(parse("[]"), Some(Vec::new()));
    }

    #[test]
    fn states_are_toned_and_named_as_the_table_does() {
        assert_eq!(tone("running"), Tone::Good);
        assert_eq!(tone("failed"), Tone::Bad);
        assert_eq!(tone("auto-restart"), Tone::Busy);
        assert_eq!(tone("dead"), Tone::Quiet);
        assert_eq!(state_name("R"), "Running");
        assert_eq!(state_name("dead"), "Dead");
        assert_eq!(state_name(""), "Unknown");
    }
}
