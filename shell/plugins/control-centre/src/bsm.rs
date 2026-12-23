//! Session actions through the session manager (`BsmSession.js`, `BsmSession.qml`).
//!
//! In a session the Bingux session manager (bsm) hosts, `BSM_SESSION_ID` is set, and bsm decides, authorises and animates every
//! lock, log out, user switch, suspend, restart and power off. The card only asks, with `bsmctl ACTION --json`, and then follows
//! the operation in the event stream of one long-lived `bsmctl monitor --json`. An accepted request is not a success: the outcome
//! is what the monitor reports for the operation's id. Nothing here draws a transition.
//!
//! Contract with `bsmctl` (`bsm/core/src/ctl.rs`, `docs/bsm/shell-integration.md`):
//!
//! * `bsmctl ACTION --json` prints one JSON line `{"operation_id": N}` and exits 0 when bsm accepted the request; on a refusal it
//!   exits non-zero with one JSON line `{"error": CODE, "message": TEXT}`.
//! * `bsmctl monitor --json` prints one `bsm_proto::MonitorEvent` per line.
//!
//! This module is the pure part: the command lines, the reading of an answer and of an event, and the tracking of one operation
//! ([`Client`]). The plugin runs the programs off its thread and feeds what they print to it.

use std::collections::{HashMap, VecDeque};

use serde_json::Value;

/// The program that makes a request: `$BINGUX_BSMCTL`, else `bsmctl` from the search path.
pub fn program() -> String {
    std::env::var("BINGUX_BSMCTL")
        .ok()
        .filter(|program| !program.is_empty())
        .unwrap_or_else(|| "bsmctl".to_owned())
}

/// Whether the session is hosted by bsm: `BSM_SESSION_ID` names it (`BsmMode.integrated`).
pub fn integrated_by_env() -> bool {
    std::env::var("BSM_SESSION_ID").is_ok_and(|id| integrated(&id))
}

/// Whether `session_id` names a session of bsm.
pub fn integrated(session_id: &str) -> bool {
    !session_id.is_empty()
}

/// What can be asked of bsm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Lock,
    Logout,
    SwitchUser,
    Suspend,
    Reboot,
    Poweroff,
}

impl Request {
    /// The word `bsmctl` takes.
    pub fn verb(self) -> &'static str {
        match self {
            Self::Lock => "lock",
            Self::Logout => "logout",
            Self::SwitchUser => "switch-user",
            Self::Suspend => "suspend",
            Self::Reboot => "reboot",
            Self::Poweroff => "poweroff",
        }
    }

    /// The command line of the request (`requestCommand`).
    pub fn command(self, program: &str) -> Vec<String> {
        vec![
            program.to_owned(),
            self.verb().to_owned(),
            "--json".to_owned(),
        ]
    }

    /// The title of the notice that says the request failed (`TITLES`).
    pub fn failure_title(self) -> &'static str {
        match self {
            Self::Lock => "Could not lock the session",
            Self::Logout => "Could not log out",
            Self::SwitchUser => "Could not switch user",
            Self::Suspend => "Could not suspend",
            Self::Reboot => "Could not restart",
            Self::Poweroff => "Could not shut down",
        }
    }
}

/// The command line of the monitor (`monitorCommand`).
pub fn monitor_command(program: &str) -> Vec<String> {
    vec![
        program.to_owned(),
        "monitor".to_owned(),
        "--json".to_owned(),
    ]
}

/// The sentence for a reason code of bsm (`MESSAGES`).
pub fn message_for(code: &str) -> &'static str {
    known_message(code).unwrap_or("The session manager reported an error.")
}

fn known_message(code: &str) -> Option<&'static str> {
    Some(match code {
        "unauthorised" => "You are not allowed to do this.",
        "invalid_account" => "That account cannot be used.",
        "no_session" => "There is no session to act on.",
        "already_locked" => "The session is already locked.",
        "busy" => "The session manager is busy. Try again in a moment.",
        "stale_generation" => "The session changed while the request was running.",
        "cancelled" => "The request was cancelled.",
        "pam_failure" => "Authentication failed.",
        "logind_failure" => "The system refused the request.",
        "output_not_ready" => "The displays are not ready yet.",
        "transition_interrupted" => "The request was interrupted by another change.",
        "inhibited" => "Another application is blocking this. Close it and try again.",
        "shutdown_rejected" => "The system did not accept the request.",
        "timeout" => "The session manager did not answer in time.",
        "helper_failure" => "A system helper failed.",
        "invalid_argument" => "The request was not valid.",
        "not_supported" => "This is not supported on this system.",
        "internal" => "The session manager hit an internal error.",
        "unavailable" => "The session manager is not available.",
        "monitor_lost" => "Lost contact with the session manager. The request may still complete.",
        "no_operation" => "The session manager accepted the request but did not name an operation.",
        _ => return None,
    })
}

/// The text shown for a failed operation: the sentence first, the reason code after it (`describeFailure`). A code bsm has no
/// sentence for shows bsm's own detail, when there is one.
pub fn describe_failure(code: &str, detail: &str) -> String {
    let sentence = match known_message(code) {
        None if !detail.is_empty() => detail,
        _ => message_for(code),
    };
    if code.is_empty() {
        sentence.to_owned()
    } else {
        format!("{sentence} ({code})")
    }
}

/// The text for the phase of an open operation (`phaseLabel`). Wording only; no timing.
pub fn phase_label(phase: &str) -> &'static str {
    match phase {
        "authorising" => "Checking permission",
        "preparing" => "Preparing",
        "animating" | "committed" => "Working",
        _ => "Waiting for the session manager",
    }
}

const PHASES: [&str; 8] = [
    "requested",
    "authorising",
    "preparing",
    "animating",
    "committed",
    "failed",
    "cancelled",
    "completed",
];
const FINAL_PHASES: [&str; 3] = ["failed", "cancelled", "completed"];
const MONITOR_EVENTS: [&str; 5] = [
    "sessions_changed",
    "foreground_changed",
    "lock_state_changed",
    "transition",
    "operation_finished",
];
/// Operations kept for ids that arrive before the request's answer does.
const KEPT_OPERATIONS: usize = 32;

/// The last line of `text` that is not blank, as a JSON object (`lastJsonLine`).
fn last_json_line(text: &str) -> Option<Value> {
    let line = text
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())?;
    serde_json::from_str::<Value>(line)
        .ok()
        .filter(Value::is_object)
}

/// An operation id as text: a whole number, or a string of 1 to 20 digits (`operationKey`).
fn operation_key(value: &Value) -> Option<String> {
    match value {
        Value::Number(number) => number.as_u64().map(|id| id.to_string()).or_else(|| {
            number
                .as_f64()
                .filter(|id| id.is_finite() && *id >= 0.0 && id.fract() == 0.0 && *id < 1e15)
                .map(|id| format!("{id:.0}"))
        }),
        Value::String(text)
            if (1..=20).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            Some(text.clone())
        }
        _ => None,
    }
}

/// What `bsmctl ACTION --json` answered (`parseRequest`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// bsm accepted the request and named the operation.
    Accepted(String),
    /// The request was refused, or could not be made: bsm's reason code and its detail.
    Refused { code: String, detail: String },
}

/// Reads the exit status and the output of a request.
pub fn parse_request(exit_ok: bool, stdout: &str, stderr: &str) -> Answer {
    let value = last_json_line(stdout);
    if exit_ok {
        return match value
            .as_ref()
            .and_then(|value| operation_key(&value["operation_id"]))
        {
            Some(id) => Answer::Accepted(id),
            None => Answer::Refused {
                code: "no_operation".to_owned(),
                detail: String::new(),
            },
        };
    }
    let mut code = String::new();
    let mut detail = String::new();
    if let Some(value) = &value {
        match &value["error"] {
            Value::Object(error) => {
                code = error
                    .get("code")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                detail = error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
            }
            Value::String(error) => code.clone_from(error),
            _ => {}
        }
        if code.is_empty() {
            code = value["code"].as_str().unwrap_or_default().to_owned();
        }
        if detail.is_empty() {
            detail = value["message"].as_str().unwrap_or_default().to_owned();
        }
    }
    if code.is_empty() {
        "unavailable".clone_into(&mut code);
    }
    if detail.is_empty() {
        detail = stderr.lines().next().unwrap_or_default().trim().to_owned();
    }
    Answer::Refused { code, detail }
}

/// One line of `bsmctl monitor --json` that this card follows (`parseMonitorEvent`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// An operation moved to `phase`.
    Transition {
        id: String,
        phase: String,
        reason: String,
    },
    /// An operation ended, with or without success.
    Finished {
        id: String,
        success: bool,
        reason: String,
    },
    /// Any other event of the stream: it says the monitor is alive and nothing else.
    Other,
}

/// Reads a line of the monitor; `None` for a line that is not a known event.
pub fn parse_event(line: &str) -> Option<Event> {
    let value: Value = serde_json::from_str(line).ok()?;
    let name = value.get("event")?.as_str()?;
    if !MONITOR_EVENTS.contains(&name) {
        return None;
    }
    let reason = value["reason"].as_str().unwrap_or_default().to_owned();
    match name {
        "transition" => {
            let id = operation_key(&value["operation_id"])?;
            let phase = value["phase"]
                .as_str()
                .filter(|phase| PHASES.contains(phase))?;
            Some(Event::Transition {
                id,
                phase: phase.to_owned(),
                reason,
            })
        }
        "operation_finished" => Some(Event::Finished {
            id: operation_key(&value["operation_id"])?,
            success: value["success"].as_bool()?,
            reason,
        }),
        _ => Some(Event::Other),
    }
}

/// Where an operation this card asked for stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// `bsmctl` has not answered yet.
    Requesting,
    /// bsm accepted it; the monitor will say how it ends.
    Pending,
    Completed,
    Failed,
    Cancelled,
}

impl Status {
    fn is_final(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

/// The operation this card asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Operation {
    pub request: Request,
    pub id: Option<String>,
    pub status: Status,
    pub phase: String,
    pub code: String,
    pub detail: String,
}

impl Operation {
    /// The text of a failed or cancelled operation, else empty (`failureText`).
    pub fn failure_text(&self) -> String {
        match self.status {
            Status::Failed | Status::Cancelled => describe_failure(&self.code, &self.detail),
            _ => String::new(),
        }
    }
}

/// What the monitor said about an operation by its id, so an event that beats the request's answer is not lost.
#[derive(Clone, Debug, Default)]
struct Known {
    phase: String,
    finished: bool,
    success: bool,
    reason: String,
}

impl Known {
    /// What the monitor said, applied to the operation (`applyKnown`).
    fn apply(&self, operation: &mut Operation) {
        if !self.phase.is_empty() {
            operation.phase.clone_from(&self.phase);
        }
        if !self.finished {
            return;
        }
        if self.phase == "cancelled" || (!self.success && self.reason == "cancelled") {
            operation.status = Status::Cancelled;
            operation.code = if self.reason.is_empty() {
                "cancelled".to_owned()
            } else {
                self.reason.clone()
            };
        } else if self.success {
            operation.status = Status::Completed;
        } else {
            operation.status = Status::Failed;
            operation.code = if self.reason.is_empty() {
                "internal".to_owned()
            } else {
                self.reason.clone()
            };
        }
    }
}

/// An operation that has just reached its end, and the notice its request asked for if it failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finished {
    pub operation: Operation,
    /// The title and the text of a notice: set when the request asked to be told of a failure and it failed.
    pub notice: Option<(String, String)>,
}

/// The client: the operations the monitor has spoken of, and the one this card asked for.
#[derive(Debug, Default)]
pub struct Client {
    seen: HashMap<String, Known>,
    order: VecDeque<String>,
    current: Option<Operation>,
    notify_on_failure: bool,
}

impl Client {
    pub fn new() -> Self {
        Self::default()
    }

    /// The operation asked for, until a new one replaces it or [`dismiss`](Self::dismiss) forgets it.
    pub fn current(&self) -> Option<&Operation> {
        self.current.as_ref()
    }

    /// Whether a request is open (`busy`).
    pub fn busy(&self) -> bool {
        self.current
            .as_ref()
            .is_some_and(|current| matches!(current.status, Status::Requesting | Status::Pending))
    }

    /// The label of the open operation's phase, empty when there is none (`phaseLabel`).
    pub fn phase_label(&self) -> &'static str {
        self.current
            .as_ref()
            .map_or("", |current| phase_label(&current.phase))
    }

    /// Starts tracking a request; false when one is open already (`request`, `begin`). `notify` asks for a notice if it fails.
    pub fn begin(&mut self, request: Request, notify: bool) -> bool {
        if self.busy() {
            return false;
        }
        self.notify_on_failure = notify;
        self.current = Some(Operation {
            request,
            id: None,
            status: Status::Requesting,
            phase: String::new(),
            code: String::new(),
            detail: String::new(),
        });
        true
    }

    /// Forgets a finished operation so the card returns to idle (`dismiss`).
    pub fn dismiss(&mut self) {
        if !self.busy() {
            self.current = None;
        }
    }

    fn remember(&mut self, id: &str, patch: Known) -> Known {
        if !self.seen.contains_key(id) {
            self.seen.insert(id.to_owned(), Known::default());
            self.order.push_back(id.to_owned());
            while self.order.len() > KEPT_OPERATIONS {
                if let Some(old) = self.order.pop_front() {
                    self.seen.remove(&old);
                }
            }
        }
        let Some(known) = self.seen.get_mut(id) else {
            return patch;
        };
        // A final outcome is never overwritten by a late or repeated event. Only a reason it lacked may still arrive.
        if known.finished {
            if known.reason.is_empty() && !patch.reason.is_empty() {
                known.reason = patch.reason;
            }
            return known.clone();
        }
        *known = patch;
        known.clone()
    }

    /// Runs `change`, then says whether it ended the operation (`setTracker`).
    fn track(&mut self, change: impl FnOnce(&mut Self)) -> Option<Finished> {
        let before = self.current.as_ref().map(|current| current.status);
        change(self);
        let after = self.current.as_ref().map(|current| current.status);
        if before == after {
            return None;
        }
        let operation = self.current.clone()?;
        if !operation.status.is_final() {
            return None;
        }
        let notice = (operation.status == Status::Failed && self.notify_on_failure).then(|| {
            (
                operation.request.failure_title().to_owned(),
                operation.failure_text(),
            )
        });
        self.notify_on_failure = false;
        Some(Finished { operation, notice })
    }

    /// `bsmctl ACTION` answered. Success only means the operation has an id and is followed from now on; what the monitor said
    /// about it already is applied (`answered`).
    pub fn answered(&mut self, answer: Answer) -> Option<Finished> {
        self.track(|client| {
            let Some(current) = client.current.as_mut() else {
                return;
            };
            if current.status != Status::Requesting {
                return;
            }
            match answer {
                Answer::Refused { code, detail } => {
                    current.status = Status::Failed;
                    current.code = code;
                    current.detail = detail;
                }
                Answer::Accepted(id) => {
                    current.id = Some(id.clone());
                    current.status = Status::Pending;
                    if let Some(known) = client.seen.get(&id) {
                        known.apply(current);
                    }
                }
            }
        })
    }

    /// The monitor said something (`observe`).
    pub fn observe(&mut self, event: &Event) -> Option<Finished> {
        self.track(|client| {
            let (id, patch) = match event {
                Event::Transition { id, phase, reason } => (
                    id,
                    Known {
                        phase: phase.clone(),
                        finished: FINAL_PHASES.contains(&phase.as_str()),
                        success: phase == "completed",
                        reason: reason.clone(),
                    },
                ),
                Event::Finished {
                    id,
                    success,
                    reason,
                } => (
                    id,
                    Known {
                        // The phase an operation was last in stays what it was.
                        phase: client
                            .seen
                            .get(id)
                            .map(|known| known.phase.clone())
                            .unwrap_or_default(),
                        finished: true,
                        success: *success,
                        reason: reason.clone(),
                    },
                ),
                Event::Other => return,
            };
            let known = client.remember(id, patch);
            let Some(current) = client.current.as_mut() else {
                return;
            };
            if current.id.as_deref() != Some(id.as_str())
                || !matches!(current.status, Status::Pending | Status::Requesting)
            {
                return;
            }
            known.apply(current);
        })
    }

    /// The monitor's stream ended while an operation was open: it fails, since the monitor is the only evidence of an outcome
    /// (`monitorLost`).
    pub fn monitor_lost(&mut self) -> Option<Finished> {
        self.track(|client| {
            if !client.busy() {
                return;
            }
            if let Some(current) = client.current.as_mut() {
                current.status = Status::Failed;
                "monitor_lost".clone_into(&mut current.code);
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn accepted(id: &str) -> Answer {
        Answer::Accepted(id.to_owned())
    }

    fn transition(id: &str, phase: &str, reason: &str) -> Event {
        Event::Transition {
            id: id.to_owned(),
            phase: phase.to_owned(),
            reason: reason.to_owned(),
        }
    }

    #[test]
    fn a_request_names_one_of_the_six_actions_and_asks_for_json() {
        assert_eq!(
            Request::SwitchUser.command("bsmctl"),
            ["bsmctl", "switch-user", "--json"]
        );
        assert_eq!(monitor_command("bsmctl"), ["bsmctl", "monitor", "--json"]);
        assert_eq!(Request::Poweroff.failure_title(), "Could not shut down");
    }

    #[test]
    fn only_a_session_with_an_id_is_integrated() {
        assert!(integrated("c1"));
        assert!(!integrated(""));
    }

    #[test]
    fn an_accepted_request_carries_the_operation_id_a_number_or_a_digit_string() {
        assert_eq!(
            parse_request(true, "{\"operation_id\": 7}\n", ""),
            accepted("7")
        );
        assert_eq!(
            parse_request(true, "noise\n{\"operation_id\":\"12\"}\n\n", ""),
            accepted("12")
        );
        for bad in [
            "{\"operation_id\": -1}",
            "{\"operation_id\": 1.5}",
            "{\"operation_id\": \"x\"}",
            "[]",
            "not json",
            "",
        ] {
            assert_eq!(
                parse_request(true, bad, ""),
                Answer::Refused {
                    code: "no_operation".to_owned(),
                    detail: String::new()
                },
                "{bad}"
            );
        }
    }

    #[test]
    fn a_refusal_gives_bsm_s_code_and_message_or_what_stderr_said() {
        let refused = |code: &str, detail: &str| Answer::Refused {
            code: code.to_owned(),
            detail: detail.to_owned(),
        };
        assert_eq!(
            parse_request(
                false,
                "{\"error\":{\"code\":\"busy\",\"message\":\"later\"}}",
                ""
            ),
            refused("busy", "later")
        );
        assert_eq!(
            parse_request(false, "{\"error\":\"inhibited\"}", ""),
            refused("inhibited", "")
        );
        assert_eq!(
            parse_request(false, "{\"code\":\"timeout\",\"message\":\"slow\"}", ""),
            refused("timeout", "slow")
        );
        assert_eq!(
            parse_request(false, "", "bsmctl: cannot connect\nsecond line"),
            refused("unavailable", "bsmctl: cannot connect")
        );
    }

    #[test]
    fn a_failure_reads_as_a_sentence_and_its_code() {
        assert_eq!(
            describe_failure("busy", ""),
            "The session manager is busy. Try again in a moment. (busy)"
        );
        assert_eq!(
            describe_failure("odd", "its own words"),
            "its own words (odd)"
        );
        assert_eq!(
            describe_failure("odd", ""),
            "The session manager reported an error. (odd)"
        );
        assert_eq!(
            describe_failure("busy", "ignored: the code has a sentence"),
            "The session manager is busy. Try again in a moment. (busy)"
        );
        assert_eq!(
            describe_failure("", ""),
            "The session manager reported an error."
        );
    }

    #[test]
    fn the_monitor_s_lines_are_read_and_unknown_ones_dropped() {
        assert_eq!(
            parse_event(
                "{\"event\":\"transition\",\"operation_id\":3,\"phase\":\"animating\",\"kind\":\"lock\"}"
            ),
            Some(transition("3", "animating", ""))
        );
        assert_eq!(
            parse_event(
                "{\"event\":\"operation_finished\",\"operation_id\":\"3\",\"success\":false,\"reason\":\"inhibited\"}"
            ),
            Some(Event::Finished {
                id: "3".to_owned(),
                success: false,
                reason: "inhibited".to_owned()
            })
        );
        assert_eq!(
            parse_event("{\"event\":\"sessions_changed\"}"),
            Some(Event::Other)
        );
        assert_eq!(
            parse_event("{\"event\":\"transition\",\"operation_id\":3,\"phase\":\"bogus\"}"),
            None
        );
        assert_eq!(
            parse_event("{\"event\":\"operation_finished\",\"operation_id\":3}"),
            None
        );
        assert_eq!(parse_event("{\"event\":\"other\"}"), None);
        assert_eq!(parse_event("nonsense"), None);
    }

    #[test]
    fn the_phases_have_their_labels() {
        assert_eq!(phase_label(""), "Waiting for the session manager");
        assert_eq!(phase_label("requested"), "Waiting for the session manager");
        assert_eq!(phase_label("authorising"), "Checking permission");
        assert_eq!(phase_label("preparing"), "Preparing");
        assert_eq!(phase_label("animating"), "Working");
        assert_eq!(phase_label("committed"), "Working");
    }

    #[test]
    fn an_accepted_request_is_not_a_success_until_the_monitor_says_so() {
        let mut client = Client::new();
        assert!(client.begin(Request::Logout, false));
        assert!(client.busy());
        assert!(!client.begin(Request::Reboot, false), "one request is open");
        assert_eq!(client.answered(accepted("5")), None);
        assert!(client.busy());
        assert_eq!(client.phase_label(), "Waiting for the session manager");
        assert_eq!(client.observe(&transition("5", "authorising", "")), None);
        assert_eq!(client.phase_label(), "Checking permission");
        let done = client
            .observe(&transition("5", "completed", ""))
            .expect("it ends");
        assert_eq!(done.operation.status, Status::Completed);
        assert!(!client.busy());
        client.dismiss();
        assert!(client.current().is_none());
    }

    #[test]
    fn an_event_that_beats_the_answer_is_applied_when_the_answer_comes() {
        let mut client = Client::new();
        client.begin(Request::Suspend, false);
        assert_eq!(
            client.observe(&transition("9", "failed", "inhibited")),
            None
        );
        let done = client.answered(accepted("9")).expect("it ends at once");
        assert_eq!(done.operation.status, Status::Failed);
        assert_eq!(done.operation.code, "inhibited");
        assert_eq!(
            done.operation.failure_text(),
            "Another application is blocking this. Close it and try again. (inhibited)"
        );
    }

    #[test]
    fn a_refusal_ends_the_request_and_a_cancelled_operation_says_so() {
        let mut client = Client::new();
        client.begin(Request::Reboot, false);
        let done = client
            .answered(Answer::Refused {
                code: "unauthorised".to_owned(),
                detail: String::new(),
            })
            .expect("a refusal ends it");
        assert_eq!(done.operation.status, Status::Failed);
        client.begin(Request::Reboot, false);
        client.answered(accepted("1"));
        let done = client
            .observe(&Event::Finished {
                id: "1".to_owned(),
                success: false,
                reason: "cancelled".to_owned(),
            })
            .expect("it ends");
        assert_eq!(done.operation.status, Status::Cancelled);
        assert_eq!(
            done.operation.failure_text(),
            "The request was cancelled. (cancelled)"
        );
    }

    #[test]
    fn a_final_outcome_is_not_overwritten_by_a_late_event() {
        let mut client = Client::new();
        client.begin(Request::Lock, false);
        client.answered(accepted("2"));
        client.observe(&transition("2", "completed", ""));
        assert_eq!(
            client.current().map(|current| current.status),
            Some(Status::Completed)
        );
        client.observe(&transition("2", "failed", "internal"));
        assert_eq!(
            client.current().map(|current| current.status),
            Some(Status::Completed)
        );
    }

    #[test]
    fn a_failed_request_that_asked_for_a_notice_has_one() {
        let mut client = Client::new();
        client.begin(Request::Lock, true);
        client.answered(accepted("4"));
        let done = client
            .observe(&Event::Finished {
                id: "4".to_owned(),
                success: false,
                reason: "already_locked".to_owned(),
            })
            .expect("it ends");
        assert_eq!(
            done.notice,
            Some((
                "Could not lock the session".to_owned(),
                "The session is already locked. (already_locked)".to_owned()
            ))
        );
        client.begin(Request::Lock, false);
        client.answered(accepted("5"));
        let done = client
            .observe(&transition("5", "failed", "busy"))
            .expect("it ends");
        assert_eq!(
            done.notice, None,
            "a request that did not ask for a notice makes none"
        );
    }

    #[test]
    fn losing_the_monitor_fails_an_open_operation_and_leaves_an_idle_client_alone() {
        let mut client = Client::new();
        assert_eq!(client.monitor_lost(), None);
        client.begin(Request::Poweroff, false);
        client.answered(accepted("6"));
        let done = client.monitor_lost().expect("it fails");
        assert_eq!(done.operation.code, "monitor_lost");
        assert_eq!(client.monitor_lost(), None);
    }

    #[test]
    fn the_client_keeps_the_last_thirty_two_operations_it_heard_of() {
        let mut client = Client::new();
        for id in 0..40 {
            client.observe(&transition(&id.to_string(), "preparing", ""));
        }
        assert_eq!(client.order.len(), KEPT_OPERATIONS);
        assert!(!client.seen.contains_key("0") && client.seen.contains_key("39"));
    }
}
