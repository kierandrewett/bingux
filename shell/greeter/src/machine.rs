//! The greeter's side of the bsm control socket, with no I/O: what each line from bsm and each act of the person does to the
//! [`Model`], and what the program must then send and arm (`greeter/BsmAuthClient.qml`).
//!
//! Every message that could belong to an earlier account, request or launch is dropped: snapshots older than the one applied,
//! prompts and results whose request or challenge is not the current one, progress that is not the launch in flight. The
//! conversation follows the account bsm says is selected: when the selection changes, the old conversation is cancelled, the
//! typed answer is cleared and a new one begins for the new account. Selecting an account only asks bsm to change what is shown;
//! it never reveals or starts a session.
//!
//! A typed answer leaves this module once, inside [`Outgoing::Response`], and is never stored or logged. Log lines name message
//! types, never contents.

use std::time::Duration;

use bsm_proto::PROTOCOL_VERSION;
use bsm_proto::control::{ClientMessage, PromptKind, ServerMessage};
use bsm_proto::error::ErrorCode;
use bsm_proto::progress::ProgressModel;
use bsm_proto::state::{OperationPhase, PowerAction, TransitionKind};
use serde_json::Value;
use zeroize::Zeroizing;

use crate::model::{Launch, Mode, Model, Phase, auth_error_text, reason_text};

/// The longest line bsm may send: 64 KiB.
pub const MAX_LINE: usize = 65_536;
/// How many times a refused request is tried again while a fade runs, and how long each wait is.
const BUSY_ATTEMPTS: u32 = 8;
const BUSY_WAIT: Duration = Duration::from_millis(600);
/// How long a changed selection is waited for before the conversation starts over for the one the greeter holds.
const SNAPSHOT_WAIT: Duration = Duration::from_millis(400);
/// How long bsm has to answer a `begin_auth`.
const ANSWER_WAIT: Duration = Duration::from_secs(5);
/// How long the ring turns after the sign-in was accepted before it stands still.
const SETTLE_WAIT: Duration = Duration::from_secs(4);

/// The timers the machine asks the program to run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Timer {
    /// A refused request is tried again (`busyWait`).
    Busy,
    /// A changed selection did not come (`snapshotWait`).
    Snapshot,
    /// bsm did not answer `begin_auth` (`answerTimeout`).
    Answer,
    /// The ring stops turning (`settleTimer`).
    Settle,
}

impl Timer {
    /// Every timer, for a program that keeps a generation for each.
    pub const ALL: [Timer; 4] = [Timer::Busy, Timer::Snapshot, Timer::Answer, Timer::Settle];
}

/// A line to bsm.
pub enum Outgoing {
    /// Anything but an answer.
    Message(ClientMessage),
    /// The typed answer. It is built into the line at the last moment and the buffer wipes itself when it is dropped.
    Response {
        challenge_id: u64,
        answer: Zeroizing<Vec<u8>>,
    },
}

impl std::fmt::Debug for Outgoing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Message(message) => write!(f, "{message:?}"),
            Self::Response { challenge_id, .. } => {
                write!(
                    f,
                    "Response {{ challenge_id: {challenge_id}, answer: <redacted> }}"
                )
            }
        }
    }
}

impl Outgoing {
    /// The line, with its newline. An answer is written byte by byte into a buffer that wipes itself.
    pub fn line(&self) -> Zeroizing<Vec<u8>> {
        match self {
            Self::Message(message) => {
                let mut line = serde_json::to_vec(message).unwrap_or_default();
                line.push(b'\n');
                Zeroizing::new(line)
            }
            Self::Response {
                challenge_id,
                answer,
            } => encode_response(*challenge_id, answer),
        }
    }
}

/// `{"type":"auth_response","challenge_id":N,"response":"..."}` and a newline, with the answer escaped as JSON by hand so that
/// it is never in a `String` or a value tree that would not be wiped.
pub fn encode_response(challenge_id: u64, answer: &[u8]) -> Zeroizing<Vec<u8>> {
    let mut line = Zeroizing::new(Vec::with_capacity(answer.len() * 6 + 64));
    line.extend_from_slice(
        format!("{{\"type\":\"auth_response\",\"challenge_id\":{challenge_id},\"response\":\"")
            .as_bytes(),
    );
    let text = String::from_utf8_lossy(answer);
    let mut utf8 = [0_u8; 4];
    for character in text.chars() {
        match character {
            '"' => line.extend_from_slice(b"\\\""),
            '\\' => line.extend_from_slice(b"\\\\"),
            '\n' => line.extend_from_slice(b"\\n"),
            '\r' => line.extend_from_slice(b"\\r"),
            '\t' => line.extend_from_slice(b"\\t"),
            character if u32::from(character) < 0x20 => {
                line.extend_from_slice(format!("\\u{:04x}", u32::from(character)).as_bytes());
            }
            character => line.extend_from_slice(character.encode_utf8(&mut utf8).as_bytes()),
        }
    }
    line.extend_from_slice(b"\"}\n");
    line
}

/// What the program must do after the machine handled something.
#[derive(Debug)]
pub enum Effect {
    /// Write a line to bsm.
    Send(Outgoing),
    /// Run `Timer` once after the delay; a timer that is armed again starts over.
    Arm(Timer, Duration),
    /// Stop the timer, if it runs.
    Disarm(Timer),
    /// A refusal: the field shakes, empties and takes the keyboard.
    Rejected,
    /// Sensitive state must go from the screen: the field empties and the keyboard returns to it.
    SecretsCleared,
    /// A prompt that takes an answer opened: the field takes the keyboard.
    PromptOpened,
    /// A line for the log: a message type or a reason, never content.
    Log(String),
}

/// What the greeter holds back for before it starts a conversation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wait {
    /// Nothing: a conversation may begin when the screen should have one.
    Free,
    /// A `begin_auth` is in flight. bsm selects the account of every `begin_auth`, so a second one sent while the first is
    /// unanswered makes the two fight over the selection: each snapshot would trigger another. At most one is in flight, and
    /// bsm's answer (or the timeout) ends the wait.
    Prompt,
    /// bsm cancelled the conversation, or the greeter asked it to change the selection. bsm cancels because it is changing the
    /// selection (an external select, a lock or switch fade): the cancel and its operation events can arrive before the snapshot
    /// that names the new account, and starting over for the account the greeter still holds would make bsm select it again and
    /// undo the change. Wait for the next snapshot (the server's selection wins), or a short while if none comes.
    Snapshot,
}

/// The model and the conversation with bsm.
pub struct Machine {
    pub model: Model,
    last_request: u64,
    /// The `begin_auth` bsm has not answered with a prompt or an error.
    auth_request: Option<u64>,
    wait: Wait,
    power_request: Option<u64>,
    select_request: Option<u64>,
    /// Answers sent since the conversation began; decides whether a failure starts the next conversation by itself.
    responses: u32,
    /// A `select_user` that bsm may answer with busy, kept to try again.
    pending_select: Option<u32>,
    /// The status line shows the busy message; the next prompt replaces it.
    busy_shown: bool,
    busy_attempts: u32,
    busy_armed: bool,
    /// The last `error` prompt of the conversation: what a refusal says when it has nothing more specific.
    error_prompt: Option<String>,
    /// Whether the sign-in was under way before the last act, to start and stop the settle timer when that changes.
    was_signing_in: bool,
}

impl Machine {
    /// A machine for a greeter whose images may come from `cache`.
    pub fn new(cache: std::path::PathBuf) -> Self {
        Self {
            model: Model::new(cache),
            last_request: 0,
            auth_request: None,
            wait: Wait::Free,
            power_request: None,
            select_request: None,
            responses: 0,
            pending_select: None,
            busy_shown: false,
            busy_attempts: 0,
            busy_armed: false,
            error_prompt: None,
            was_signing_in: false,
        }
    }

    fn next_request(&mut self) -> u64 {
        self.last_request += 1;
        self.last_request
    }

    fn send(fx: &mut Vec<Effect>, message: ClientMessage) {
        fx.push(Effect::Send(Outgoing::Message(message)));
    }

    /// Ends every act: starts and stops the ring's settle timer as the sign-in begins and ends.
    fn finish(&mut self, fx: &mut Vec<Effect>) {
        let signing_in = self.model.signing_in();
        if signing_in != self.was_signing_in {
            self.was_signing_in = signing_in;
            self.model.signing_in_settled = false;
            fx.push(if signing_in {
                Effect::Arm(Timer::Settle, SETTLE_WAIT)
            } else {
                Effect::Disarm(Timer::Settle)
            });
        }
    }

    // ---- The connection --------------------------------------------------------------------------------------------------

    /// The socket is up: greet bsm.
    pub fn connected(&mut self) -> Vec<Effect> {
        let mut fx = Vec::new();
        self.model.connected = true;
        self.model.fatal_error.clear();
        Self::send(
            &mut fx,
            ClientMessage::Hello {
                version: PROTOCOL_VERSION,
            },
        );
        self.finish(&mut fx);
        fx
    }

    /// The socket went away: drops the conversation and the operation, keeps the last appearance on screen.
    pub fn disconnected(&mut self) -> Vec<Effect> {
        let mut fx = Vec::new();
        self.model.disconnected();
        self.auth_request = None;
        self.wait = Wait::Free;
        self.power_request = None;
        self.select_request = None;
        self.pending_select = None;
        self.busy_attempts = 0;
        self.error_prompt = None;
        fx.push(Effect::SecretsCleared);
        for timer in [Timer::Busy, Timer::Snapshot, Timer::Answer] {
            fx.push(Effect::Disarm(timer));
        }
        self.busy_armed = false;
        self.finish(&mut fx);
        fx
    }

    // ---- What the person does --------------------------------------------------------------------------------------------

    /// Asks bsm to show another account. The conversation for it begins when bsm's snapshot confirms the selection.
    pub fn select_user(&mut self, uid: u32) -> Vec<Effect> {
        let mut fx = Vec::new();
        if self.model.selected_uid == Some(uid) {
            self.reconcile(&mut fx);
            self.finish(&mut fx);
            return fx;
        }
        self.cancel_conversation(&mut fx);
        self.model.reset_conversation();
        fx.push(Effect::SecretsCleared);
        self.select_request = Some(self.next_request());
        self.pending_select = Some(uid);
        // bsm answers with a snapshot naming the new account. Until it arrives the old one is still "selected": a begin_auth for
        // it would be stale.
        self.wait = Wait::Snapshot;
        fx.push(Effect::Arm(Timer::Snapshot, SNAPSHOT_WAIT));
        Self::send(&mut fx, ClientMessage::SelectUser { uid });
        self.finish(&mut fx);
        fx
    }

    /// Hands the typed answer to bsm, once. The caller has already taken it out of its field.
    pub fn respond(&mut self, answer: Zeroizing<Vec<u8>>) -> Vec<Effect> {
        let mut fx = Vec::new();
        if !self.model.prompt_open() || self.model.challenge_id == 0 {
            return fx;
        }
        let challenge_id = self.model.challenge_id;
        self.model.phase = Phase::Verifying;
        self.model.prompt_kind = None;
        self.model.prompt_text.clear();
        self.model.status_text.clear();
        self.model.status_is_error = false;
        self.error_prompt = None;
        self.responses += 1;
        fx.push(Effect::Send(Outgoing::Response {
            challenge_id,
            answer,
        }));
        self.finish(&mut fx);
        fx
    }

    /// "Try again" (or Retry after a failed launch): a fresh conversation, nothing kept.
    pub fn retry(&mut self) -> Vec<Effect> {
        let mut fx = Vec::new();
        self.model.dismiss_launch();
        self.model.reset_conversation();
        fx.push(Effect::SecretsCleared);
        self.reconcile(&mut fx);
        self.finish(&mut fx);
        fx
    }

    /// Leaving a failed launch tells bsm, which keeps the failed progress in its snapshots until it is cancelled (any operation
    /// id will do) or retried.
    pub fn back_to_accounts(&mut self) -> Vec<Effect> {
        let mut fx = Vec::new();
        if self.model.launch_failed() {
            Self::send(
                &mut fx,
                ClientMessage::CancelOperation {
                    operation_id: self.model.operation_id,
                },
            );
        }
        self.model.dismiss_launch();
        self.model.reset_conversation();
        fx.push(Effect::SecretsCleared);
        self.reconcile(&mut fx);
        self.finish(&mut fx);
        fx
    }

    /// Asks bsm for a power action. bsm decides whether it is allowed and answers with operation events.
    pub fn power(&mut self, action: PowerAction) -> Vec<Effect> {
        let mut fx = Vec::new();
        self.model.clear_operation();
        self.model.power_action = Some(action);
        self.model.operation_phase = Some(OperationPhase::Requested);
        let request_id = self.next_request();
        self.power_request = Some(request_id);
        Self::send(&mut fx, ClientMessage::Power { request_id, action });
        self.finish(&mut fx);
        fx
    }

    /// Cancels the operation in flight, if bsm still lets it be.
    pub fn cancel_operation(&mut self) -> Vec<Effect> {
        let mut fx = Vec::new();
        if self.model.operation_id != 0 {
            Self::send(
                &mut fx,
                ClientMessage::CancelOperation {
                    operation_id: self.model.operation_id,
                },
            );
        }
        fx
    }

    // ---- The conversation ------------------------------------------------------------------------------------------------

    fn cancel_conversation(&mut self, fx: &mut Vec<Effect>) {
        if self.model.challenge_id != 0 {
            Self::send(
                fx,
                ClientMessage::CancelAuth {
                    challenge_id: self.model.challenge_id,
                },
            );
        }
        self.auth_request = None;
        self.end_prompt_wait();
    }

    /// bsm answered the `begin_auth` in flight, or it is no longer wanted: the wait for its prompt is over. A wait for a
    /// snapshot is not.
    fn end_prompt_wait(&mut self) {
        if self.wait == Wait::Prompt {
            self.wait = Wait::Free;
        }
    }

    fn begin_auth(&mut self, fx: &mut Vec<Effect>) {
        if !self.model.can_authenticate() || self.model.phase != Phase::Idle {
            return;
        }
        let Some(uid) = self.model.selected_uid else {
            return;
        };
        self.cancel_conversation(fx);
        self.responses = 0;
        self.error_prompt = None;
        let request_id = self.next_request();
        self.auth_request = Some(request_id);
        self.wait = Wait::Prompt;
        fx.push(Effect::Arm(Timer::Answer, ANSWER_WAIT));
        self.model.auth_uid = Some(uid);
        self.model.challenge_id = 0;
        self.model.phase = Phase::Waiting;
        let intent = self.model.intent();
        Self::send(
            fx,
            ClientMessage::BeginAuth {
                request_id,
                uid,
                intent,
            },
        );
    }

    /// Starts a conversation when the screen should have one and has none, and ends one that no longer matches the selected
    /// account.
    pub fn reconcile(&mut self, fx: &mut Vec<Effect>) {
        // Wait for bsm's answer to the begin_auth in flight; the answer (or the timeout) reconciles again against the latest
        // snapshot.
        if self.wait != Wait::Free {
            return;
        }
        if self.model.phase != Phase::Idle && self.model.auth_uid != self.model.selected_uid {
            self.cancel_conversation(fx);
            self.model.reset_conversation();
            fx.push(Effect::SecretsCleared);
        }
        if self.model.can_authenticate() && self.model.phase == Phase::Idle {
            self.begin_auth(fx);
        }
    }

    /// bsm answered the `begin_auth` in flight.
    fn answered(&mut self, fx: &mut Vec<Effect>) {
        self.busy_attempts = 0;
        fx.push(Effect::Disarm(Timer::Answer));
        self.end_prompt_wait();
    }

    fn retry_after_busy(&mut self, fx: &mut Vec<Effect>) {
        if !self.busy_armed {
            self.busy_armed = true;
            fx.push(Effect::Arm(Timer::Busy, BUSY_WAIT));
        }
    }

    fn run_busy_retry(&mut self, fx: &mut Vec<Effect>) {
        self.busy_armed = false;
        fx.push(Effect::Disarm(Timer::Busy));
        if let Some(uid) = self.pending_select {
            self.select_request = Some(self.next_request());
            Self::send(fx, ClientMessage::SelectUser { uid });
            return;
        }
        self.reconcile(fx);
    }

    /// A timer the machine armed ran out.
    pub fn timer(&mut self, timer: Timer) -> Vec<Effect> {
        let mut fx = Vec::new();
        match timer {
            Timer::Busy => self.run_busy_retry(&mut fx),
            Timer::Snapshot => {
                self.end_snapshot_wait();
                self.reconcile(&mut fx);
            }
            Timer::Answer => {
                self.end_prompt_wait();
                self.model.reset_conversation();
                fx.push(Effect::SecretsCleared);
            }
            Timer::Settle => self.model.signing_in_settled = true,
        }
        self.finish(&mut fx);
        fx
    }

    // ---- What bsm says ---------------------------------------------------------------------------------------------------

    /// One line from bsm, without its newline.
    pub fn line(&mut self, line: &[u8]) -> Vec<Effect> {
        let mut fx = Vec::new();
        if line.is_empty() || line.len() > MAX_LINE {
            fx.push(Effect::Log(
                "dropped a message of unexpected size".to_owned(),
            ));
            return fx;
        }
        let Ok(value) = serde_json::from_slice::<Value>(line) else {
            fx.push(Effect::Log("dropped a malformed message".to_owned()));
            return fx;
        };
        let Some(kind) = value.get("type").and_then(Value::as_str).map(str::to_owned) else {
            fx.push(Effect::Log("dropped a message without a type".to_owned()));
            return fx;
        };
        if kind == "snapshot" {
            self.handle_snapshot(&value, &mut fx);
        } else {
            match serde_json::from_value::<ServerMessage>(value) {
                Ok(message) => self.handle(message, &mut fx),
                Err(_) => fx.push(Effect::Log(format!(
                    "ignoring a message of an unknown or malformed type ({kind})"
                ))),
            }
        }
        self.finish(&mut fx);
        fx
    }

    fn handle(&mut self, message: ServerMessage, fx: &mut Vec<Effect>) {
        match message {
            // Taken from the value, not typed: an account with an odd field is shown with the default.
            ServerMessage::Snapshot(_) => {}
            ServerMessage::AuthPrompt {
                request_id,
                challenge_id,
                kind,
                text,
            } => self.handle_prompt(request_id, challenge_id, kind, text, fx),
            ServerMessage::AuthResult {
                challenge_id,
                ok,
                code,
                message,
            } => self.handle_result(challenge_id, ok, code, &message, fx),
            ServerMessage::Progress(model) => {
                self.apply_progress(model);
            }
            ServerMessage::Operation {
                operation_id,
                kind,
                phase,
                reason,
            } => {
                self.apply_operation(operation_id, kind, phase, reason, fx);
                if self.busy_armed
                    && matches!(
                        phase,
                        OperationPhase::Completed
                            | OperationPhase::Failed
                            | OperationPhase::Cancelled
                    )
                {
                    self.run_busy_retry(fx);
                } else if !self.model.power_active() && !self.model.signing_in() {
                    self.reconcile(fx);
                }
            }
            ServerMessage::Error {
                request_id,
                code,
                message,
            } => self.handle_error(request_id, code, &message, fx),
        }
    }

    /// The snapshot a selection waited for came, or the wait ran out.
    fn end_snapshot_wait(&mut self) {
        if self.wait == Wait::Snapshot {
            self.wait = Wait::Free;
        }
    }

    fn handle_snapshot(&mut self, raw: &Value, fx: &mut Vec<Effect>) {
        self.end_snapshot_wait();
        fx.push(Effect::Disarm(Timer::Snapshot));
        let challenge = self.model.challenge_id;
        if !self.apply_snapshot(raw, fx) {
            return;
        }
        if self.model.selected_uid.is_some() && self.model.selected_uid == self.pending_select {
            self.pending_select = None;
            self.busy_attempts = 0;
        }
        // An account or mode change ended the conversation locally; tell bsm too, then follow the new selection.
        if challenge != 0 && self.model.challenge_id == 0 && self.model.phase == Phase::Idle {
            Self::send(
                fx,
                ClientMessage::CancelAuth {
                    challenge_id: challenge,
                },
            );
        }
        self.reconcile(fx);
    }

    /// Applies a snapshot unless it is older than what is already shown. Returns whether it was applied.
    fn apply_snapshot(&mut self, raw: &Value, fx: &mut Vec<Effect>) -> bool {
        let Some(revision) = raw.get("revision").and_then(Value::as_u64) else {
            return false;
        };
        let Some(users) = raw.get("users").and_then(Value::as_array) else {
            return false;
        };
        if self
            .model
            .revision
            .is_some_and(|applied| revision <= applied)
        {
            return false;
        }
        let users: Vec<_> = users
            .iter()
            .filter_map(|user| self.model.normalise_user(user))
            .collect();
        let mode = raw.get("mode").and_then(Value::as_object);
        let unlocking = mode
            .and_then(|mode| mode.get("mode"))
            .and_then(Value::as_str)
            == Some("unlock");
        let kind = if unlocking { Mode::Unlock } else { Mode::Login };
        let owner = if unlocking {
            mode.and_then(|mode| mode.get("uid"))
                .and_then(Value::as_u64)
                .and_then(|uid| u32::try_from(uid).ok())
        } else {
            None
        };
        let selected = raw
            .get("selected_uid")
            .and_then(Value::as_u64)
            .and_then(|uid| u32::try_from(uid).ok());

        // bsm selects the account of every begin_auth: a selection that is the one being authenticated is the confirmation,
        // not a change.
        let account_changed = (selected != self.model.selected_uid
            && selected != self.model.auth_uid)
            || kind != self.model.mode
            || owner != self.model.unlock_uid;
        self.model.revision = Some(revision);
        self.model.mode = kind;
        self.model.unlock_uid = owner;
        self.model.users = users;
        self.model.selected_uid = selected;
        self.model.hostname = raw
            .get("hostname")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        self.model.reduce_motion = raw.get("reduce_motion").and_then(Value::as_bool) == Some(true);
        self.model.synced = true;
        if account_changed {
            self.model.handed_over = false;
            self.model.reset_conversation();
            self.error_prompt = None;
            fx.push(Effect::SecretsCleared);
        }

        // Progress: take bsm's model unless it is the launch already shown and not newer. A snapshot without progress ends the
        // launch view.
        let incoming = raw
            .get("progress")
            .filter(|value| !value.is_null())
            .and_then(|value| serde_json::from_value::<ProgressModel>(value.clone()).ok());
        match incoming {
            None => {
                self.model.progress = None;
                self.model.dismissed_launch = None;
            }
            Some(incoming) => {
                let newer = match &self.model.progress {
                    Some(current) => {
                        current.model.session != incoming.session
                            || current.model.generation != incoming.generation
                            || incoming.revision > current.model.revision
                    }
                    None => true,
                };
                if newer {
                    self.model.progress = Some(Launch { model: incoming });
                }
            }
        }
        true
    }

    /// A progress event moves the bar only for the launch in flight: one that bsm announced in a snapshot, or the launch that
    /// follows the greeter's own accepted sign-in. A stale revision or another launch is dropped.
    fn apply_progress(&mut self, incoming: ProgressModel) -> bool {
        match &self.model.progress {
            Some(current) => {
                if current.model.session != incoming.session
                    || current.model.generation != incoming.generation
                    || incoming.revision <= current.model.revision
                {
                    return false;
                }
            }
            None => {
                if !self.model.signing_in() {
                    return false;
                }
            }
        }
        self.model.progress = Some(Launch { model: incoming });
        true
    }

    fn apply_operation(
        &mut self,
        id: u64,
        kind: TransitionKind,
        phase: OperationPhase,
        reason: Option<ErrorCode>,
        fx: &mut Vec<Effect>,
    ) {
        // Operations of a power request the greeter sent drive the status line; any other operation only matters when it fails
        // after the sign-in.
        let reason_code = reason.map(ErrorCode::as_str).unwrap_or_default();
        self.model.operation_id = id;
        self.model.operation_kind = Some(kind);
        self.model.operation_phase = Some(phase);
        self.model.operation_reason = reason_code.to_owned();
        if matches!(
            kind,
            TransitionKind::NewLoginFade | TransitionKind::UnlockSlideUp
        ) {
            self.model.handed_over = matches!(
                phase,
                OperationPhase::Animating | OperationPhase::Committed | OperationPhase::Completed
            );
        } else if phase == OperationPhase::Requested {
            self.model.handed_over = false;
        }
        if self.model.power_action.is_none()
            && phase == OperationPhase::Failed
            && self.model.signing_in()
        {
            self.model.phase = Phase::Idle;
            self.model.status_text = if reason_code.is_empty() {
                "Signing in did not complete".to_owned()
            } else {
                format!("Signing in did not complete: {}", reason_text(reason_code))
            };
            self.model.status_is_error = true;
            fx.push(Effect::Rejected);
        }
        if phase == OperationPhase::Completed {
            self.model.power_action = None;
        }
    }

    fn handle_prompt(
        &mut self,
        request_id: Option<u64>,
        challenge_id: u64,
        kind: PromptKind,
        text: String,
        fx: &mut Vec<Effect>,
    ) {
        let first = request_id.is_some();
        if let Some(request) = request_id {
            // The first prompt of a conversation answers the begin_auth.
            if self.auth_request != Some(request) {
                return;
            }
            self.answered(fx);
            if self.model.challenge_id == 0 {
                self.model.challenge_id = challenge_id;
            }
        }
        if challenge_id != self.model.challenge_id || self.model.phase == Phase::SigningIn {
            return;
        }
        match kind {
            PromptKind::Secret | PromptKind::Visible => {
                if self.busy_shown {
                    self.busy_shown = false;
                    self.model.status_text.clear();
                    self.model.status_is_error = false;
                }
                self.model.prompt_kind = Some(kind);
                self.model.prompt_text = text;
                self.model.phase = Phase::Prompting;
                fx.push(Effect::PromptOpened);
            }
            PromptKind::Info | PromptKind::Error => {
                self.model.status_is_error = kind == PromptKind::Error;
                if kind == PromptKind::Error {
                    self.error_prompt = Some(text.clone());
                }
                self.model.status_text = text;
            }
        }
        if first {
            // The screen may have moved to another account while bsm was answering: follow the latest snapshot.
            self.reconcile(fx);
        }
    }

    fn handle_result(
        &mut self,
        challenge_id: u64,
        ok: bool,
        code: Option<ErrorCode>,
        message: &str,
        fx: &mut Vec<Effect>,
    ) {
        if challenge_id != self.model.challenge_id || self.model.challenge_id == 0 {
            return;
        }
        self.model.challenge_id = 0;
        self.model.prompt_kind = None;
        self.model.prompt_text.clear();
        if ok {
            self.model.phase = Phase::SigningIn;
            self.model.status_text.clear();
            self.model.status_is_error = false;
            self.error_prompt = None;
            return;
        }
        if code == Some(ErrorCode::Cancelled) {
            self.model.phase = Phase::Idle;
            self.wait = Wait::Snapshot;
            fx.push(Effect::Arm(Timer::Snapshot, SNAPSHOT_WAIT));
            return;
        }
        self.model.phase = Phase::Idle;
        // What the stack said before it refused is the reason: the lockout's "The account is locked ..." is worth more than the
        // result's "Authentication failure".
        self.model.status_text = self
            .error_prompt
            .take()
            .unwrap_or_else(|| auth_error_text(code, message));
        self.model.status_is_error = true;
        fx.push(Effect::Rejected);
        // A rejected password starts the next attempt at once. A conversation that failed before any answer was given (a locked
        // account, a broken service) waits for the user instead of looping.
        if self.responses > 0 {
            self.begin_auth(fx);
        }
    }

    fn handle_error(
        &mut self,
        request_id: Option<u64>,
        code: ErrorCode,
        message: &str,
        fx: &mut Vec<Effect>,
    ) {
        let is_auth_request = request_id.is_some() && request_id == self.auth_request;
        if matches!(code, ErrorCode::StaleGeneration | ErrorCode::Cancelled) {
            // bsm refused the begin_auth because the selection is no longer the account it named: drop it, do not resend, and
            // follow the next snapshot (or the short wait) to the account bsm selected.
            if is_auth_request {
                self.auth_request = None;
                fx.push(Effect::Disarm(Timer::Answer));
                self.model.phase = Phase::Idle;
                self.model.challenge_id = 0;
                self.wait = Wait::Snapshot;
                fx.push(Effect::Arm(Timer::Snapshot, SNAPSHOT_WAIT));
            }
            return;
        }
        if code == ErrorCode::Busy {
            let is_select = !is_auth_request
                && self.pending_select.is_some()
                && (request_id.is_none() || request_id == self.select_request);
            if is_auth_request || is_select {
                if is_auth_request {
                    self.auth_request = None;
                    fx.push(Effect::Disarm(Timer::Answer));
                    self.end_prompt_wait();
                    self.model.phase = Phase::Idle;
                    self.model.challenge_id = 0;
                }
                // A lock or switch fade can outlast one wait: keep waiting for it, quietly, a bounded number of times before
                // telling the person. What bsm says is what is shown ("too many failed attempts; wait before trying again").
                if self.busy_attempts < BUSY_ATTEMPTS {
                    self.busy_attempts += 1;
                    self.retry_after_busy(fx);
                } else {
                    self.busy_attempts = 0;
                    self.pending_select = None;
                    self.select_request = None;
                    self.model.status_text = auth_error_text(Some(ErrorCode::Busy), message);
                    self.model.status_is_error = true;
                    self.busy_shown = true;
                    fx.push(Effect::Rejected);
                }
                return;
            }
        }
        if code == ErrorCode::NotSupported {
            self.model.fatal_error = "This greeter does not match the session manager".to_owned();
            return;
        }
        if is_auth_request {
            let followed = self.model.auth_uid;
            self.auth_request = None;
            self.answered(fx);
            self.model.phase = Phase::Idle;
            self.model.challenge_id = 0;
            self.model.status_text = auth_error_text(Some(code), message);
            self.model.status_is_error = true;
            fx.push(Effect::Rejected);
            // A failure before any answer waits for the person ("Try again"), unless the screen moved on to another account
            // while bsm was answering.
            if followed != self.model.selected_uid {
                self.reconcile(fx);
            }
            return;
        }
        if request_id.is_some() && request_id == self.power_request {
            self.power_request = None;
            self.model.operation_phase = Some(OperationPhase::Failed);
            self.model.operation_reason = code.as_str().to_owned();
            return;
        }
        if request_id.is_some() && request_id == self.select_request {
            self.select_request = None;
            self.model.status_text = "That account is not available".to_owned();
            self.model.status_is_error = true;
        }
    }

    /// The state the state file reports: booleans, ids and phases; never a prompt, an answer, a name or a path.
    pub fn state_json(&self) -> Value {
        let model = &self.model;
        serde_json::json!({
            "connected": model.connected,
            "synced": model.synced,
            "revision": model.revision.map_or(-1, |revision| i64::try_from(revision).unwrap_or(i64::MAX)),
            "mode": if model.unlock_mode() { "unlock" } else { "login" },
            "users": model.users.len(),
            "availability": model.users.iter().map(|user| user.availability.name()).collect::<Vec<_>>(),
            "selectedUid": model.selected_uid.map_or(-1, i64::from),
            "phase": model.phase.name(),
            "canSwitchUser": model.can_switch_user(),
            "canAuthenticate": model.can_authenticate(),
            "showProgress": model.show_progress(),
            "signingIn": model.signing_in(),
            "quiet": model.quiet(),
            "operation": {
                "id": model.operation_id,
                "kind": model.operation_kind.map_or(Value::String(String::new()), |kind| {
                    serde_json::to_value(kind).unwrap_or(Value::Null)
                }),
                "phase": model.operation_phase.map_or(Value::String(String::new()), |phase| {
                    serde_json::to_value(phase).unwrap_or(Value::Null)
                }),
                "transitionRunning": model.transition_running(),
            },
            "busy": model.busy(),
            "gesture": model.gesture,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Availability;
    use serde_json::json;

    const CACHE: &str = "/cache";

    fn machine() -> Machine {
        Machine::new(std::path::PathBuf::from(CACHE))
    }

    fn user(uid: u32, name: &str, availability: &str) -> Value {
        json!({
            "uid": uid, "user_name": name.to_lowercase(), "display_name": name, "avatar_path": null, "avatar_rev": 0,
            "wallpaper_path": null, "wallpaper_blur_path": null, "wallpaper_rev": 0, "show_personal_images": true,
            "appearance": {"color_scheme": "dark", "accent": "#3584e4", "clock_format": "24h", "reduce_motion": false},
            "availability": availability, "session": null
        })
    }

    fn snapshot(
        revision: u64,
        mode: Value,
        selected: Option<u32>,
        users: Vec<Value>,
        progress: Value,
    ) -> Value {
        json!({
            "type": "snapshot", "revision": revision, "mode": mode, "selected_uid": selected, "users": users,
            "progress": progress, "reduce_motion": false, "hostname": "bingux"
        })
    }

    fn feed(machine: &mut Machine, value: Value) -> Vec<Effect> {
        machine.line(value.to_string().as_bytes())
    }

    fn sent(effects: &[Effect]) -> Vec<Value> {
        effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Send(Outgoing::Message(message)) => serde_json::to_value(message).ok(),
                Effect::Send(Outgoing::Response { challenge_id, .. }) => {
                    Some(json!({"type": "auth_response", "challenge_id": challenge_id}))
                }
                _ => None,
            })
            .collect()
    }

    fn kinds(effects: &[Effect]) -> Vec<String> {
        sent(effects)
            .iter()
            .filter_map(|message| message["type"].as_str().map(str::to_owned))
            .collect()
    }

    fn has(effects: &[Effect], wanted: impl Fn(&Effect) -> bool) -> bool {
        effects.iter().any(wanted)
    }

    /// A connected machine on the login screen that has asked for Alex's password: returns the challenge and the request ids.
    fn at_prompt() -> (Machine, u64, u64) {
        let mut machine = machine();
        machine.connected();
        let users = vec![
            user(1000, "Alex", "not_signed_in"),
            user(1001, "Sam", "not_signed_in"),
        ];
        let effects = feed(
            &mut machine,
            snapshot(1, json!({"mode": "login"}), Some(1000), users, Value::Null),
        );
        let begin = sent(&effects);
        assert_eq!(begin[0]["type"], "begin_auth");
        assert_eq!(begin[0]["uid"], 1000);
        assert_eq!(begin[0]["intent"], "login");
        let request = begin[0]["request_id"].as_u64().expect("a request id");
        feed(
            &mut machine,
            json!({"type": "auth_prompt", "request_id": request, "challenge_id": 100, "kind": "secret", "text": "Password: "}),
        );
        assert_eq!(machine.model.phase, Phase::Prompting);
        (machine, request, 100)
    }

    #[test]
    fn connecting_says_hello_with_the_protocol_version() {
        let mut machine = machine();
        let effects = machine.connected();
        assert_eq!(sent(&effects), vec![json!({"type": "hello", "version": 1})]);
        assert!(machine.model.connected);
    }

    #[test]
    fn a_snapshot_starts_a_conversation_for_the_selected_account() {
        let (machine, _, _) = at_prompt();
        assert_eq!(machine.model.prompt_placeholder(), "Password");
        assert!(machine.model.can_submit());
        assert_eq!(
            machine.model.status_line(),
            "Enter your password to sign in"
        );
    }

    #[test]
    fn the_answer_leaves_once_and_the_phase_follows_it() {
        let (mut machine, _, challenge) = at_prompt();
        let effects = machine.respond(Zeroizing::new(b"hunter2".to_vec()));
        assert_eq!(machine.model.phase, Phase::Verifying);
        assert_eq!(
            sent(&effects),
            vec![json!({"type": "auth_response", "challenge_id": challenge})]
        );
        assert!(format!("{effects:?}").contains("<redacted>"));
        assert!(!format!("{effects:?}").contains("hunter2"));
        // A second answer to the same prompt is not sent.
        assert!(
            machine
                .respond(Zeroizing::new(b"again".to_vec()))
                .is_empty()
        );
    }

    #[test]
    fn an_answer_is_escaped_as_json() {
        let answer = "pa\"ss\\w\u{e9}rd\n\u{1}\u{1f600}";
        let line = encode_response(7, answer.as_bytes());
        let parsed: Value = serde_json::from_slice(&line).expect("the line is JSON");
        assert_eq!(parsed["type"], "auth_response");
        assert_eq!(parsed["challenge_id"], 7);
        assert_eq!(parsed["response"], answer);
        assert!(line.ends_with(b"\n"));
        let typed = ClientMessage::AuthResponse {
            challenge_id: 7,
            response: answer.to_owned(),
        };
        assert_eq!(serde_json::to_value(&typed).expect("a message"), parsed);
    }

    #[test]
    fn a_rejected_password_shows_the_reason_and_starts_over_at_once() {
        let (mut machine, _, challenge) = at_prompt();
        machine.respond(Zeroizing::new(b"wrong".to_vec()));
        let effects = feed(
            &mut machine,
            json!({"type": "auth_result", "challenge_id": challenge, "ok": false, "code": "pam_failure", "message": "Authentication failure"}),
        );
        assert!(has(&effects, |effect| matches!(effect, Effect::Rejected)));
        assert_eq!(kinds(&effects), vec!["begin_auth"]);
        assert_eq!(machine.model.status_text, "Authentication failure");
        assert!(machine.model.status_line_is_error());
        assert_eq!(machine.model.phase, Phase::Waiting);
    }

    #[test]
    fn the_stacks_own_error_text_is_not_lost_to_the_result() {
        let (mut machine, _, challenge) = at_prompt();
        machine.respond(Zeroizing::new(b"wrong".to_vec()));
        feed(
            &mut machine,
            json!({"type": "auth_prompt", "request_id": null, "challenge_id": challenge, "kind": "error", "text": "The account is locked due to 3 failed logins."}),
        );
        feed(
            &mut machine,
            json!({"type": "auth_result", "challenge_id": challenge, "ok": false, "code": "pam_failure", "message": "Authentication failure"}),
        );
        assert_eq!(
            machine.model.status_text,
            "The account is locked due to 3 failed logins."
        );
        assert!(machine.model.status_is_error);
    }

    #[test]
    fn a_failure_before_any_answer_waits_for_the_person() {
        let (mut machine, _, challenge) = at_prompt();
        let effects = feed(
            &mut machine,
            json!({"type": "auth_result", "challenge_id": challenge, "ok": false, "code": "helper_failure", "message": "the authentication helper is not available"}),
        );
        assert!(
            kinds(&effects).is_empty(),
            "it does not begin again by itself"
        );
        assert_eq!(
            machine.model.status_text,
            "the authentication helper is not available"
        );
        assert!(machine.model.can_retry());
        let again = machine.retry();
        assert_eq!(kinds(&again), vec!["begin_auth"]);
    }

    #[test]
    fn an_error_for_begin_auth_waits_for_the_person_and_shows_bsms_words() {
        let mut machine = machine();
        machine.connected();
        let users = vec![user(1000, "Alex", "not_signed_in")];
        let effects = feed(
            &mut machine,
            snapshot(1, json!({"mode": "login"}), Some(1000), users, Value::Null),
        );
        let request = sent(&effects)[0]["request_id"]
            .as_u64()
            .expect("a request id");
        let effects = feed(
            &mut machine,
            json!({"type": "error", "request_id": request, "code": "helper_failure", "message": "the authentication helper is not available"}),
        );
        assert!(
            kinds(&effects).is_empty(),
            "no loop of begin_auth against a broken service"
        );
        assert_eq!(
            machine.model.status_text,
            "the authentication helper is not available"
        );
        assert_eq!(machine.model.phase, Phase::Idle);
        assert!(machine.model.can_retry());
    }

    #[test]
    fn a_cooldown_is_waited_out_quietly_and_then_said_in_bsms_words() {
        let mut machine = machine();
        machine.connected();
        let users = vec![user(1000, "Alex", "not_signed_in")];
        let effects = feed(
            &mut machine,
            snapshot(1, json!({"mode": "login"}), Some(1000), users, Value::Null),
        );
        let mut request = sent(&effects)[0]["request_id"]
            .as_u64()
            .expect("a request id");
        let cooldown = "too many failed attempts; wait before trying again";
        for attempt in 1..=BUSY_ATTEMPTS {
            let effects = feed(
                &mut machine,
                json!({"type": "error", "request_id": request, "code": "busy", "message": cooldown}),
            );
            assert!(
                has(&effects, |effect| matches!(
                    effect,
                    Effect::Arm(Timer::Busy, _)
                )),
                "attempt {attempt} waits"
            );
            assert!(
                machine.model.status_text.is_empty(),
                "attempt {attempt} says nothing yet"
            );
            let effects = machine.timer(Timer::Busy);
            let begin = sent(&effects);
            assert_eq!(
                begin[0]["type"], "begin_auth",
                "attempt {attempt} asks again"
            );
            request = begin[0]["request_id"].as_u64().expect("a request id");
        }
        let effects = feed(
            &mut machine,
            json!({"type": "error", "request_id": request, "code": "busy", "message": cooldown}),
        );
        assert!(has(&effects, |effect| matches!(effect, Effect::Rejected)));
        assert_eq!(machine.model.status_text, cooldown);
        assert!(machine.model.status_is_error);
        assert!(machine.model.can_retry());
    }

    #[test]
    fn choosing_another_account_cancels_the_conversation_first() {
        let (mut machine, _, challenge) = at_prompt();
        let effects = machine.select_user(1001);
        assert_eq!(kinds(&effects), vec!["cancel_auth", "select_user"]);
        assert!(has(&effects, |effect| matches!(
            effect,
            Effect::SecretsCleared
        )));
        assert_eq!(sent(&effects)[0]["challenge_id"], challenge);
        // Until bsm names the new account nothing begins for the old one.
        assert_eq!(machine.model.phase, Phase::Idle);
        assert!(machine.model.status_text.is_empty());
        let users = vec![
            user(1000, "Alex", "not_signed_in"),
            user(1001, "Sam", "not_signed_in"),
        ];
        let effects = feed(
            &mut machine,
            snapshot(2, json!({"mode": "login"}), Some(1001), users, Value::Null),
        );
        let begin = sent(&effects);
        assert!(
            begin
                .iter()
                .any(|message| message["type"] == "begin_auth" && message["uid"] == 1001)
        );
    }

    #[test]
    fn a_stale_snapshot_prompt_and_result_are_dropped() {
        let (mut machine, request, challenge) = at_prompt();
        // An older revision changes nothing.
        let users = vec![user(1002, "Robin", "not_signed_in")];
        feed(
            &mut machine,
            snapshot(1, json!({"mode": "login"}), Some(1002), users, Value::Null),
        );
        assert_eq!(machine.model.selected_uid, Some(1000));
        // A prompt of another challenge, and a first prompt answering another request, are not shown.
        feed(
            &mut machine,
            json!({"type": "auth_prompt", "request_id": null, "challenge_id": challenge + 1, "kind": "info", "text": "stale"}),
        );
        feed(
            &mut machine,
            json!({"type": "auth_prompt", "request_id": request + 9, "challenge_id": 55, "kind": "secret", "text": "stale"}),
        );
        assert!(machine.model.status_text.is_empty());
        assert_eq!(machine.model.challenge_id, challenge);
        // A result for another challenge is ignored.
        feed(
            &mut machine,
            json!({"type": "auth_result", "challenge_id": challenge + 1, "ok": true, "code": null, "message": ""}),
        );
        assert_eq!(machine.model.phase, Phase::Prompting);
    }

    #[test]
    fn a_conversation_that_bsm_cancelled_waits_for_the_next_snapshot() {
        let (mut machine, _, challenge) = at_prompt();
        let effects = feed(
            &mut machine,
            json!({"type": "auth_result", "challenge_id": challenge, "ok": false, "code": "cancelled", "message": "cancelled"}),
        );
        assert!(has(&effects, |effect| matches!(
            effect,
            Effect::Arm(Timer::Snapshot, _)
        )));
        assert!(kinds(&effects).is_empty());
        let effects = machine.timer(Timer::Snapshot);
        assert_eq!(
            kinds(&effects),
            vec!["begin_auth"],
            "after the wait it starts over for the account it holds"
        );
    }

    #[test]
    fn an_accepted_answer_signs_in_and_the_ring_settles_after_four_seconds() {
        let (mut machine, _, challenge) = at_prompt();
        machine.respond(Zeroizing::new(b"secret".to_vec()));
        let effects = feed(
            &mut machine,
            json!({"type": "auth_result", "challenge_id": challenge, "ok": true, "code": null, "message": ""}),
        );
        assert!(machine.model.signing_in());
        assert!(has(&effects, |effect| matches!(
            effect,
            Effect::Arm(Timer::Settle, _)
        )));
        assert_eq!(machine.model.status_line(), "Signing in\u{2026}");
        assert!(!machine.model.quiet());
        machine.timer(Timer::Settle);
        assert!(machine.model.quiet());
    }

    #[test]
    fn progress_follows_one_launch_and_only_newer_revisions() {
        let mut machine = machine();
        machine.connected();
        let users = vec![user(1000, "Alex", "starting")];
        let progress = |revision: u64, reached: Vec<&str>| {
            json!({"session": "s0000000b", "generation": 7, "revision": revision, "reached": reached,
                   "counted_stage": null, "done": 0, "total": 0, "failure": null})
        };
        feed(
            &mut machine,
            snapshot(
                1,
                json!({"mode": "login"}),
                Some(1000),
                users,
                progress(1, vec!["auth_accepted"]),
            ),
        );
        assert!(machine.model.show_progress());
        let mut event = progress(3, vec!["auth_accepted", "pam_session"]);
        event["type"] = json!("progress");
        feed(&mut machine, event);
        assert_eq!(
            machine
                .model
                .progress
                .as_ref()
                .map(|launch| launch.model.revision),
            Some(3)
        );
        // An older revision and another launch are dropped.
        let mut stale = progress(2, vec!["auth_accepted"]);
        stale["type"] = json!("progress");
        feed(&mut machine, stale);
        let mut other = progress(9, vec![]);
        other["type"] = json!("progress");
        other["generation"] = json!(8);
        feed(&mut machine, other);
        assert_eq!(
            machine
                .model
                .progress
                .as_ref()
                .map(|launch| launch.model.revision),
            Some(3)
        );
        // Leaving the launch hides it until bsm names another.
        machine.back_to_accounts();
        assert!(!machine.model.show_progress());
    }

    #[test]
    fn progress_with_no_launch_shown_is_accepted_only_while_signing_in() {
        let (mut machine, _, challenge) = at_prompt();
        let event = json!({"type": "progress", "session": "s0000000b", "generation": 7, "revision": 1, "reached": ["auth_accepted"],
                           "counted_stage": null, "done": 0, "total": 0, "failure": null});
        feed(&mut machine, event.clone());
        assert!(machine.model.progress.is_none(), "not signing in: dropped");
        machine.respond(Zeroizing::new(b"x".to_vec()));
        feed(
            &mut machine,
            json!({"type": "auth_result", "challenge_id": challenge, "ok": true, "code": null, "message": ""}),
        );
        feed(&mut machine, event);
        assert!(machine.model.progress.is_some());
    }

    #[test]
    fn a_failed_launch_is_left_with_a_cancel_and_a_new_conversation() {
        let mut machine = machine();
        machine.connected();
        let users = vec![user(1000, "Alex", "not_signed_in")];
        let failed = json!({"session": "s0000000b", "generation": 7, "revision": 5, "reached": ["auth_accepted"],
            "counted_stage": null, "done": 0, "total": 0,
            "failure": {"stage": "pam_session", "code": "timeout", "message": "slow"}});
        feed(
            &mut machine,
            snapshot(1, json!({"mode": "login"}), Some(1000), users, failed),
        );
        assert!(machine.model.launch_failed());
        machine.model.operation_id = 600;
        let effects = machine.back_to_accounts();
        let messages = sent(&effects);
        assert_eq!(messages[0]["type"], "cancel_operation");
        assert_eq!(messages[0]["operation_id"], 600);
        assert!(!machine.model.show_progress());
        assert!(
            messages
                .iter()
                .any(|message| message["type"] == "begin_auth")
        );
    }

    #[test]
    fn a_power_request_is_cancellable_until_it_is_carried_out() {
        let (mut machine, _, _) = at_prompt();
        let effects = machine.power(PowerAction::Reboot);
        let message = &sent(&effects)[0];
        assert_eq!(message["type"], "power");
        assert_eq!(message["action"], "reboot");
        assert_eq!(machine.model.status_line(), "Restarting\u{2026}");
        for (phase, cancellable) in [
            ("requested", true),
            ("authorising", true),
            ("preparing", true),
            ("animating", false),
        ] {
            feed(
                &mut machine,
                json!({"type": "operation", "operation_id": 600, "kind": "power_fade", "phase": phase, "reason": null}),
            );
            assert_eq!(
                machine.model.operation_cancellable(),
                cancellable,
                "{phase}"
            );
        }
        let effects = machine.cancel_operation();
        assert_eq!(sent(&effects)[0]["operation_id"], 600);
        feed(
            &mut machine,
            json!({"type": "operation", "operation_id": 600, "kind": "power_fade", "phase": "cancelled", "reason": null}),
        );
        assert_eq!(machine.model.status_line(), "Cancelled");
    }

    #[test]
    fn a_refused_power_request_says_why() {
        let (mut machine, _, _) = at_prompt();
        machine.power(PowerAction::PowerOff);
        feed(
            &mut machine,
            json!({"type": "operation", "operation_id": 601, "kind": "power_fade", "phase": "failed", "reason": "unauthorised"}),
        );
        assert_eq!(
            machine.model.status_line(),
            "Could not complete this request: not allowed"
        );
        assert!(machine.model.status_line_is_error());
    }

    #[test]
    fn an_operation_in_authorising_does_not_hide_switch_user() {
        let (mut machine, _, _) = at_prompt();
        feed(
            &mut machine,
            json!({"type": "operation", "operation_id": 500, "kind": "new_login_fade", "phase": "authorising", "reason": null}),
        );
        assert!(machine.model.can_switch_user());
        feed(
            &mut machine,
            json!({"type": "operation", "operation_id": 500, "kind": "lock", "phase": "preparing", "reason": null}),
        );
        assert!(!machine.model.can_switch_user());
    }

    #[test]
    fn a_protocol_mismatch_is_fatal_and_says_so() {
        let mut machine = machine();
        machine.connected();
        feed(
            &mut machine,
            json!({"type": "error", "request_id": null, "code": "not_supported", "message": "version"}),
        );
        assert_eq!(
            machine.model.status_line(),
            "This greeter does not match the session manager"
        );
        assert!(machine.model.status_line_is_error());
    }

    #[test]
    fn lines_that_are_not_messages_are_dropped_without_a_word_of_their_content() {
        let mut machine = machine();
        for line in [
            &b""[..],
            b"not json",
            b"[1,2]",
            b"{\"no\":\"type\"}",
            b"{\"type\":\"whatever\",\"secret\":\"x\"}",
        ] {
            let effects = machine.line(line);
            assert!(kinds(&effects).is_empty());
            for effect in &effects {
                if let Effect::Log(text) = effect {
                    assert!(!text.contains("secret"), "{text}");
                }
            }
        }
        let big = vec![b'a'; MAX_LINE + 1];
        assert!(has(&machine.line(&big), |effect| matches!(
            effect,
            Effect::Log(_)
        )));
    }

    #[test]
    fn losing_the_connection_clears_the_conversation_and_the_operation() {
        let (mut machine, _, _) = at_prompt();
        machine.power(PowerAction::Suspend);
        let effects = machine.disconnected();
        assert!(has(&effects, |effect| matches!(
            effect,
            Effect::SecretsCleared
        )));
        assert!(!machine.model.connected);
        assert_eq!(machine.model.phase, Phase::Idle);
        assert!(machine.model.power_action.is_none());
        assert_eq!(
            machine.model.status_line(),
            "Waiting for the session manager"
        );
        // The last accounts stay for the screen to draw.
        assert_eq!(machine.model.users.len(), 2);
    }

    #[test]
    fn the_locked_screen_unlocks_for_its_owner_and_switches_for_anyone_else() {
        let mut machine = machine();
        machine.connected();
        let users = vec![
            user(1000, "Alex", "running_locked"),
            user(1001, "Sam", "not_signed_in"),
        ];
        let mode = json!({"mode": "unlock", "session": "s0000000a", "uid": 1000});
        let effects = feed(
            &mut machine,
            snapshot(1, mode.clone(), Some(1000), users.clone(), Value::Null),
        );
        assert_eq!(sent(&effects)[0]["intent"], "unlock");
        assert!(machine.model.unlock_mode());
        let effects = machine.select_user(1001);
        assert!(kinds(&effects).contains(&"select_user".to_owned()));
        let effects = feed(
            &mut machine,
            snapshot(2, mode, Some(1001), users, Value::Null),
        );
        let begin = sent(&effects);
        let begin = begin
            .iter()
            .find(|message| message["type"] == "begin_auth")
            .expect("a conversation");
        assert_eq!(begin["intent"], "switch");
        assert_eq!(begin["uid"], 1001);
    }

    #[test]
    fn the_status_line_follows_its_priority() {
        let (mut machine, _, _) = at_prompt();
        machine.model.status_text = "A message".to_owned();
        assert_eq!(machine.model.status_line(), "A message");
        machine.model.power_action = Some(PowerAction::Suspend);
        machine.model.operation_phase = Some(OperationPhase::Preparing);
        assert_eq!(machine.model.status_line(), "Suspending\u{2026}");
        machine.model.fatal_error = "fatal".to_owned();
        assert_eq!(machine.model.status_line(), "fatal");
    }

    #[test]
    fn the_hints_follow_what_the_greeter_knows() {
        let mut machine = machine();
        assert_eq!(machine.model.hint(), "Waiting for the session manager");
        machine.connected();
        assert_eq!(machine.model.hint(), "Starting");
        feed(
            &mut machine,
            snapshot(1, json!({"mode": "login"}), None, vec![], Value::Null),
        );
        assert_eq!(machine.model.hint(), "No accounts are available");
        let users = vec![
            user(1000, "Alex", "not_signed_in"),
            user(1003, "Dana", "unavailable"),
        ];
        feed(
            &mut machine,
            snapshot(
                2,
                json!({"mode": "login"}),
                None,
                users.clone(),
                Value::Null,
            ),
        );
        assert_eq!(machine.model.hint(), "Choose an account");
        feed(
            &mut machine,
            snapshot(3, json!({"mode": "login"}), Some(1003), users, Value::Null),
        );
        assert_eq!(machine.model.hint(), "This account is unavailable");
        assert!(!machine.model.can_authenticate());
        assert_eq!(
            machine.model.selected_user().map(|user| user.availability),
            Some(Availability::Unavailable)
        );
    }

    #[test]
    fn the_state_file_holds_booleans_ids_and_phases_only() {
        let (machine, _, _) = at_prompt();
        let state = machine.state_json();
        assert_eq!(state["phase"], "prompting");
        assert_eq!(state["selectedUid"], 1000);
        assert_eq!(state["canSwitchUser"], true);
        let text = state.to_string();
        assert!(!text.contains("Alex") && !text.contains("Password"));
    }
}
