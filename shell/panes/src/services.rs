//! The metrics popup's Services page: reading `systemctl` and acting on units (`ServicesPanel.qml`).
//!
//! `systemctl list-units --type=service --all --output=json` is read on a worker thread, one run at a time, when the page opens,
//! when the scope changes and every ten seconds while the page is showing. A list that cannot be read is not an empty list: the
//! page says so and offers to try again. Start, stop and restart run `systemctl --no-ask-password ACTION -- UNITS` and the list
//! is read again when they end.

use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};

use bingux_shell_host::LateWaker;

use crate::wire;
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
pub fn start(wake: &LateWaker) -> Handle {
    let (send, commands) = mpsc::channel::<Request>();
    let (replies, receive) = wire::channel::<Message>(wake);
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
    list_with("systemctl", scope)
}

/// [`list`] with the service manager's control program named, so a test can stand in for it.
fn list_with(program: &str, scope: Scope) -> Option<Vec<Unit>> {
    let output = Command::new("timeout")
        .args(["10s", program, scope.flag()])
        .args([
            "list-units",
            "--type=service",
            "--all",
            "--output=json",
            "--no-pager",
        ])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !output.stderr.iter().all(u8::is_ascii_whitespace) {
        return None;
    }
    parse(&String::from_utf8_lossy(&output.stdout))
}

fn act(scope: Scope, action: Action, units: &[String]) -> bool {
    act_with("systemctl", scope, action, units)
}

fn act_with(program: &str, scope: Scope, action: Action, units: &[String]) -> bool {
    Command::new("timeout")
        .args([
            "30s",
            program,
            scope.flag(),
            "--no-ask-password",
            action.verb(),
            "--",
        ])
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

    /// A control program that is a script: it logs its arguments to `log` and then runs `body`.
    ///
    /// A child process writes the script, not this one. Tests run on threads of one process, and a thread that forks while this
    /// process still holds the script open for writing gives its child a copy of that descriptor: running the script then fails
    /// with "text file busy" until the child has called exec.
    fn fake(dir: &std::path::Path, body: &str) -> (String, std::path::PathBuf) {
        use std::io::Write;
        use std::process::{Command, Stdio};

        let (program, log) = (dir.join("systemctl"), dir.join("calls"));
        let mut writer = Command::new("sh")
            .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
            .arg(&program)
            .stdin(Stdio::piped())
            .spawn()
            .expect("sh");
        writer
            .stdin
            .take()
            .expect("its input")
            .write_all(
                format!("#!/bin/sh\necho \"$@\" >> '{}'\n{body}\n", log.display()).as_bytes(),
            )
            .expect("the script");
        assert!(
            writer.wait().expect("sh ends").success(),
            "the script was written"
        );
        (program.display().to_string(), log)
    }

    #[test]
    fn a_list_is_read_in_the_scope_asked_for() {
        let dir = tempfile::tempdir().expect("a scratch directory");
        let (program, log) = fake(
            dir.path(),
            r#"echo '[{"unit":"a.service","description":"A","sub":"running"}]'"#,
        );
        let units = list_with(&program, Scope::User).expect("the list is read");
        assert_eq!(units.len(), 1);
        assert_eq!(units[0].unit, "a.service");
        let calls = std::fs::read_to_string(log).expect("the call is logged");
        assert!(calls.starts_with("--user list-units"), "{calls}");
        assert!(calls.contains("--output=json"), "{calls}");
    }

    #[test]
    fn a_manager_that_complains_is_an_unreadable_list() {
        let dir = tempfile::tempdir().expect("a scratch directory");
        let (program, _) = fake(
            dir.path(),
            "echo 'Failed to connect to bus' >&2\necho '[]'\nexit 1",
        );
        assert_eq!(list_with(&program, Scope::System), None);
    }

    #[test]
    fn an_action_names_its_units_after_two_dashes_and_reports_how_it_ended() {
        let dir = tempfile::tempdir().expect("a scratch directory");
        let (program, log) = fake(dir.path(), "exit 0");
        let units = vec!["a.service".to_owned(), "b.service".to_owned()];
        assert!(act_with(&program, Scope::System, Action::Restart, &units));
        let calls = std::fs::read_to_string(log).expect("the call is logged");
        assert_eq!(
            calls.trim(),
            "--system --no-ask-password restart -- a.service b.service"
        );
        let (failing, _) = fake(dir.path(), "exit 1");
        assert!(!act_with(&failing, Scope::System, Action::Stop, &units));
    }
}
