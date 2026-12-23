//! The daemon's socket (`InstallerClient.qml`): one request for each connection. The protocol sends one request line, then zero or
//! more events and exactly one terminal line (`result` or `error`); `cancel` uses a connection of its own.
//!
//! Each request runs on a [`Worker`] of its own, so the plugin thread never waits on the socket: the worker reads lines, queues
//! the events and wakes the shell. A connection that ends before its terminal line is told as the QML tells it.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use bingux_shell_host::{LateWaker, Worker};
use serde_json::{Value, json};

use crate::probe::Probe;

/// What the socket tells the plugin.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The probe's answer.
    Probed(Probe),
    /// The probe failed: the daemon's message, or that it is not reachable.
    ProbeFailed(String),
    /// An install phase: its name, the percent (none while unknown) and the daemon's words.
    Progress {
        phase: String,
        percent: Option<f64>,
        message: String,
    },
    /// A line of the log.
    Log(String),
    /// The install ended well: the `data` of the result.
    Finished(Value),
    /// The install ended badly.
    Failed { code: String, message: String },
    /// A line for the log about the cancel request.
    CancelNote(String),
}

/// What a request is, which decides what its lines and its loss mean.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Probe,
    Install,
    Cancel,
}

/// The text of a lost connection.
pub const UNREACHABLE: &str = "The installer service is not reachable.";
pub const STOPPED: &str = "The installer service stopped before it finished.";

/// Reads one line of a reply: `Some(events)` and whether the line was terminal.
pub fn decode(kind: Kind, line: &str) -> (Vec<Event>, bool) {
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        return (Vec::new(), false);
    };
    let text = |key: &str| {
        message
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    let name = message.get("event").and_then(Value::as_str).unwrap_or("");
    match (kind, name) {
        (Kind::Probe, "result") => (
            vec![
                match Probe::from_data(message.get("data").unwrap_or(&Value::Null)) {
                    Ok(probe) => Event::Probed(probe),
                    Err(why) => Event::ProbeFailed(why),
                },
            ],
            true,
        ),
        (Kind::Probe, "error") => {
            let mut why = text("message");
            if why.is_empty() {
                why = text("code");
            }
            if why.is_empty() {
                why = "probe failed".to_owned();
            }
            (vec![Event::ProbeFailed(why)], true)
        }
        (Kind::Install, "progress") => {
            let phase = text("phase");
            let words = text("message");
            let mut events = vec![Event::Progress {
                phase: phase.clone(),
                percent: message.get("percent").and_then(Value::as_f64),
                message: words.clone(),
            }];
            if !words.is_empty() {
                events.push(Event::Log(format!("[{phase}] {words}")));
            }
            (events, false)
        }
        (Kind::Install, "log") => (vec![Event::Log(text("message"))], false),
        (Kind::Install, "result") => (
            vec![Event::Finished(
                message.get("data").cloned().unwrap_or_else(|| json!({})),
            )],
            true,
        ),
        (Kind::Install, "error") => {
            let mut code = text("code");
            if code.is_empty() {
                code = "internal".to_owned();
            }
            (
                vec![Event::Failed {
                    code,
                    message: text("message"),
                }],
                true,
            )
        }
        (Kind::Cancel, "error") => {
            let mut why = text("message");
            if why.is_empty() {
                why = text("code");
            }
            (vec![Event::CancelNote(format!("Cancel: {why}"))], true)
        }
        (Kind::Cancel, "result") => (Vec::new(), true),
        _ => (Vec::new(), false),
    }
}

/// What a connection that ended with no terminal line means.
pub fn lost(kind: Kind) -> Event {
    match kind {
        Kind::Probe => Event::ProbeFailed(UNREACHABLE.to_owned()),
        Kind::Install => Event::Failed {
            code: "unavailable".to_owned(),
            message: STOPPED.to_owned(),
        },
        Kind::Cancel => {
            Event::CancelNote("Cancel: the installer service is not reachable.".to_owned())
        }
    }
}

struct Run {
    done: Arc<AtomicBool>,
    _worker: Worker,
}

/// The daemon, as the plugin thread sees it.
pub struct Client {
    socket: PathBuf,
    waker: LateWaker,
    queue: Arc<Mutex<Vec<Event>>>,
    runs: Vec<Run>,
}

impl Client {
    pub fn new(socket: PathBuf, waker: LateWaker) -> Self {
        Self {
            socket,
            waker,
            queue: Arc::new(Mutex::new(Vec::new())),
            runs: Vec::new(),
        }
    }

    /// Where the daemon listens: `$BINGUX_INSTALLER_SOCKET`, else `/run/bingux-installer.sock`.
    pub fn default_socket() -> PathBuf {
        std::env::var_os("BINGUX_INSTALLER_SOCKET")
            .filter(|path| !path.is_empty())
            .map_or_else(
                || PathBuf::from("/run/bingux-installer.sock"),
                PathBuf::from,
            )
    }

    pub fn probe(&mut self) {
        self.send(Kind::Probe, json!({"op": "probe"}));
    }

    pub fn install(&mut self, plan: Value) {
        self.send(Kind::Install, json!({"op": "install", "plan": plan}));
    }

    pub fn cancel(&mut self) {
        self.send(Kind::Cancel, json!({"op": "cancel"}));
    }

    /// The events since the last call, in order.
    pub fn take(&self) -> Vec<Event> {
        std::mem::take(&mut *self.queue.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn send(&mut self, kind: Kind, request: Value) {
        // A finished request's worker is joined here, at once: its thread has ended.
        self.runs.retain(|run| !run.done.load(Ordering::Acquire));
        let queue = Arc::clone(&self.queue);
        let waker = self.waker.clone();
        let socket = self.socket.clone();
        let done = Arc::new(AtomicBool::new(false));
        let finished = Arc::clone(&done);
        let held: Arc<Mutex<Option<UnixStream>>> = Arc::new(Mutex::new(None));
        let ending = Arc::clone(&held);
        let push = move |events: Vec<Event>| {
            if events.is_empty() {
                return;
            }
            queue
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .extend(events);
            waker.wake();
        };
        let name = match kind {
            Kind::Probe => "installer-probe",
            Kind::Install => "installer-install",
            Kind::Cancel => "installer-cancel",
        };
        let spawned = Worker::spawn(
            name,
            // A read that waits ends when the socket is shut down under it.
            move || {
                if let Some(stream) = ending.lock().unwrap_or_else(PoisonError::into_inner).take() {
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                }
            },
            move |stop| {
                let outcome = converse(kind, &socket, &request, &held, &push, stop);
                if let Some(event) = outcome {
                    push(vec![event]);
                }
                finished.store(true, Ordering::Release);
            },
        );
        match spawned {
            Ok(worker) => self.runs.push(Run {
                done,
                _worker: worker,
            }),
            Err(_) => {
                self.queue
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(lost(kind));
                self.waker.wake();
            }
        }
    }
}

/// One conversation. Answers the event that tells a loss, or none when the terminal line came.
fn converse(
    kind: Kind,
    socket: &PathBuf,
    request: &Value,
    held: &Arc<Mutex<Option<UnixStream>>>,
    push: &impl Fn(Vec<Event>),
    stop: &bingux_shell_host::Stop,
) -> Option<Event> {
    // A daemon that is not there, or a connection that breaks before the request is out, is a loss like any other.
    let Ok(mut stream) = UnixStream::connect(socket) else {
        return Some(lost(kind));
    };
    let Ok(reader) = stream.try_clone() else {
        return Some(lost(kind));
    };
    *held.lock().unwrap_or_else(PoisonError::into_inner) = stream.try_clone().ok();
    if stop.is_set() {
        return None;
    }
    let mut line = request.to_string();
    line.push('\n');
    if stream.write_all(line.as_bytes()).is_err() || stream.flush().is_err() {
        return Some(lost(kind));
    }
    for reply in BufReader::new(reader).lines() {
        let Ok(reply) = reply else {
            break;
        };
        let (events, terminal) = decode(kind, &reply);
        push(events);
        if terminal {
            return None;
        }
    }
    if stop.is_set() {
        return None;
    }
    Some(lost(kind))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_probe_result_is_a_probe_and_ends_the_request() {
        let (events, terminal) = decode(
            Kind::Probe,
            r#"{"event":"result","ok":true,"data":{"firmware":"uefi","disks":[]}}"#,
        );
        assert!(terminal);
        assert!(matches!(&events[0], Event::Probed(probe) if probe.firmware == "uefi"));
    }

    #[test]
    fn a_probe_result_that_does_not_parse_fails_the_probe_with_the_reason() {
        let (events, terminal) = decode(
            Kind::Probe,
            r#"{"event":"result","ok":true,"data":{"disks":[{"path":"/dev/vda","size_bytes":"big"}]}}"#,
        );
        assert!(terminal);
        assert!(
            matches!(&events[0], Event::ProbeFailed(why) if why.contains("invalid type")),
            "{events:?}"
        );
    }

    #[test]
    fn a_probe_error_says_its_message_or_its_code() {
        let (events, _) = decode(
            Kind::Probe,
            r#"{"event":"error","code":"busy","message":"another"}"#,
        );
        assert_eq!(events, [Event::ProbeFailed("another".to_owned())]);
        let (events, _) = decode(Kind::Probe, r#"{"event":"error","code":"busy"}"#);
        assert_eq!(events, [Event::ProbeFailed("busy".to_owned())]);
    }

    #[test]
    fn progress_sets_the_phase_and_is_logged_with_its_phase() {
        let (events, terminal) = decode(
            Kind::Install,
            r#"{"event":"progress","phase":"copy","percent":42,"message":"copying"}"#,
        );
        assert!(!terminal);
        assert_eq!(
            events,
            [
                Event::Progress {
                    phase: "copy".to_owned(),
                    percent: Some(42.0),
                    message: "copying".to_owned()
                },
                Event::Log("[copy] copying".to_owned())
            ]
        );
        let (events, _) = decode(
            Kind::Install,
            r#"{"event":"progress","phase":"mount","percent":null,"message":""}"#,
        );
        assert_eq!(events.len(), 1, "an empty message is not logged");
        assert!(matches!(&events[0], Event::Progress { percent: None, .. }));
    }

    #[test]
    fn an_install_ends_in_a_result_or_an_error_and_cancel_only_reports_errors() {
        let (events, terminal) = decode(
            Kind::Install,
            r#"{"event":"result","ok":true,"data":{"disk":"/dev/vda"}}"#,
        );
        assert!(
            terminal && matches!(&events[0], Event::Finished(data) if data["disk"] == "/dev/vda")
        );
        let (events, terminal) = decode(
            Kind::Install,
            r#"{"event":"error","code":"storage_failed","message":"no"}"#,
        );
        assert!(terminal);
        assert_eq!(
            events,
            [Event::Failed {
                code: "storage_failed".to_owned(),
                message: "no".to_owned()
            }]
        );
        let (events, _) = decode(
            Kind::Cancel,
            r#"{"event":"error","code":"no_install","message":"no install is running"}"#,
        );
        assert_eq!(
            events,
            [Event::CancelNote(
                "Cancel: no install is running".to_owned()
            )]
        );
        assert_eq!(
            decode(Kind::Cancel, r#"{"event":"result","ok":true}"#),
            (Vec::new(), true)
        );
    }

    #[test]
    fn a_line_that_is_not_json_is_ignored() {
        assert_eq!(decode(Kind::Install, "not json"), (Vec::new(), false));
    }

    #[test]
    fn a_lost_connection_is_told_for_each_kind() {
        assert_eq!(
            lost(Kind::Probe),
            Event::ProbeFailed(UNREACHABLE.to_owned())
        );
        assert_eq!(
            lost(Kind::Install),
            Event::Failed {
                code: "unavailable".to_owned(),
                message: STOPPED.to_owned()
            }
        );
    }
}
