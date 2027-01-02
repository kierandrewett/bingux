//! The authentication conversation: what the Quickshell `Greetd` service (the connection, its states) and `GreeterAuthentication.qml`
//! (what the screen is told of them) do between them, as one value with no socket and no thread. Every method answers the
//! [`Effect`]s the caller must carry out; nothing here waits.
//!
//! greetd answers each request once, in order. The QML's client did not keep that order and could take the answer to a
//! `cancel_session` for the start of a conversation that a person began a moment later; here every request has its place in a queue of
//! expected answers, and the answers to a cancelled conversation are dropped.

use std::collections::VecDeque;

use zeroize::Zeroize;

use crate::catalog::Session;
use crate::greetd::{ErrorKind, MessageKind, Reply, Request};

/// The text greetd gave in an older version for a refused password.
const OLD_FAILURE: &str = "pam_authenticate failed";
/// What greetd's worker reports for a refusal by the PAM stack (`pam_authenticate: AUTH_ERR`, `USER_UNKNOWN`, `MAXTRIES`): the
/// description is the PAM error's own name, which a person is not shown.
const PAM_REFUSAL: &str = "pam_authenticate:";
/// The text greetd gives when a conversation is already open for the connection.
const ALREADY_OPEN: &str = "a session is already being configured";

/// What the connection is in (`GreetdState`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Inactive,
    Authenticating,
    ReadyToLaunch,
    Launching,
    Launched,
}

/// What the caller must do for the conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Write a request to greetd.
    Send(Request),
    /// Ask which biometric methods the account has.
    Biometrics(String),
    /// Write the choice this login makes.
    Remember { user: String, session: String },
    /// Start the exit motion; [`Auth::finish`] when it is over.
    ExitTimer,
    /// greetd took the session: the greeter's own session ends, which lets greetd start the person's.
    EndSession,
    /// Something went wrong that the journal should have (never a typed text).
    Warn(String),
}

/// What an answer in the queue is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Expect {
    /// A request whose answer drives the conversation.
    Answer,
    /// A request of a conversation that was cancelled since, or the cancel itself: the answer is dropped.
    Dropped,
}

/// What is left to do before the session may start, once greetd has taken the credentials: the exit motion must be over and the choice
/// written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Handover {
    /// No login is on its way.
    Idle,
    Waiting {
        exited: bool,
        remembered: bool,
    },
    /// `start_session` was sent.
    Sent,
}

#[derive(Clone)]
pub struct Auth {
    available: bool,
    state: State,
    awaiting: VecDeque<Expect>,
    /// The screen is waiting for a response (what `GreeterAuthentication.responseRequired` holds): it stays true after a failure,
    /// when the conversation is over, so that the next answer opens a new one.
    pub response_required: bool,
    pub response_visible: bool,
    pub prompt: String,
    pub status: String,
    pub status_is_error: bool,
    pub fingerprint: bool,
    pub face: bool,
    pub user: String,
    pub session: Option<Session>,
    pending_response: Option<String>,
    handover: Handover,
    /// How many times a question was put to the person since the start: a new count takes the keyboard to the field.
    pub prompts: u32,
    /// How many answers were refused since the start (the status turned to an error): a new count shakes the field.
    pub refusals: u32,
}

impl std::fmt::Debug for Auth {
    /// The answer held for the next conversation is a password: it is not printed.
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Auth")
            .field("state", &self.state)
            .field("user", &self.user)
            .field("response_required", &self.response_required)
            .field("response_visible", &self.response_visible)
            .field("prompt", &self.prompt)
            .field("status", &self.status)
            .field("holds_an_answer", &self.pending_response.is_some())
            .finish_non_exhaustive()
    }
}

impl Drop for Auth {
    fn drop(&mut self) {
        self.forget_held_answer();
    }
}

impl Auth {
    /// Wipes and drops the answer held for the next conversation.
    fn forget_held_answer(&mut self) {
        if let Some(held) = &mut self.pending_response {
            held.zeroize();
        }
        self.pending_response = None;
    }

    /// A conversation with greetd, which is `available` when a socket was asked for.
    pub fn new(available: bool) -> Self {
        Self {
            available,
            state: State::Inactive,
            awaiting: VecDeque::new(),
            response_required: false,
            response_visible: false,
            prompt: String::new(),
            status: String::new(),
            status_is_error: false,
            fingerprint: false,
            face: false,
            user: String::new(),
            session: None,
            pending_response: None,
            handover: Handover::Idle,
            prompts: 0,
            refusals: 0,
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn available(&self) -> bool {
        self.available
    }

    /// A conversation is open or its credentials were taken (`active`).
    pub fn active(&self) -> bool {
        matches!(self.state, State::Authenticating | State::ReadyToLaunch)
    }

    /// The credentials were taken and the session is on its way (`finishing`).
    pub fn finishing(&self) -> bool {
        matches!(
            self.state,
            State::ReadyToLaunch | State::Launching | State::Launched
        )
    }

    /// What the hint line says while the status is empty (`updateHint`).
    pub fn hint(&self) -> &'static str {
        match (self.fingerprint, self.face) {
            (true, true) => "Face, fingerprint or enter your password",
            (true, false) => "Fingerprint or enter your password",
            (false, true) => "Face or enter your password",
            (false, false) => "Enter your password",
        }
    }

    /// The line over the field: the status, or the hint.
    pub fn status_text(&self) -> &str {
        if self.status.is_empty() {
            self.hint()
        } else {
            &self.status
        }
    }

    fn set_status(&mut self, text: impl Into<String>, error: bool) {
        self.status = text.into();
        if error && !self.status_is_error {
            self.refusals += 1;
        }
        self.status_is_error = error;
    }

    /// The account to sign in changed: what was known of its biometrics is not known of this one (`onUserNameChanged`).
    pub fn set_user(&mut self, user: &str) {
        if self.user != user {
            self.user = user.to_owned();
            self.fingerprint = false;
            self.face = false;
        }
    }

    /// The biometric probe of `user` came back. An answer for an account that is not the one shown any more is dropped.
    pub fn biometrics(&mut self, user: &str, fingerprint: bool, face: bool) {
        if user == self.user {
            self.fingerprint = fingerprint;
            self.face = face;
        }
    }

    fn send(&mut self, request: Request, effects: &mut Vec<Effect>) {
        self.awaiting.push_back(Expect::Answer);
        effects.push(Effect::Send(request));
    }

    /// Cancels the conversation at greetd and leaves it inactive (`setActive(false)`): every answer still to come for what was asked
    /// before is dropped. A held answer never outlives the conversation it was for.
    fn cancel_session(&mut self, effects: &mut Vec<Effect>) {
        self.forget_held_answer();
        self.response_visible = false;
        if self.state == State::Inactive {
            return;
        }
        for expected in &mut self.awaiting {
            *expected = Expect::Dropped;
        }
        self.awaiting.push_back(Expect::Dropped);
        effects.push(Effect::Send(Request::CancelSession));
        self.set_inactive();
    }

    fn set_inactive(&mut self) {
        self.state = State::Inactive;
        self.handover = Handover::Idle;
    }

    fn create_session(&mut self, effects: &mut Vec<Effect>) {
        self.send(
            Request::CreateSession {
                username: self.user.clone(),
            },
            effects,
        );
        self.state = State::Authenticating;
    }

    /// Opens a conversation for the account (`start`).
    pub fn start(&mut self) -> Vec<Effect> {
        let mut effects = Vec::new();
        if !self.available {
            self.set_status(
                "Sign-in is not available. Restart the computer and try again.",
                true,
            );
            return effects;
        }
        if self.user.is_empty() || self.state != State::Inactive {
            return effects;
        }
        if !self.status_is_error {
            self.status.clear();
        }
        self.response_required = false;
        self.response_visible = false;
        self.forget_held_answer();
        self.prompt.clear();
        effects.push(Effect::Biometrics(self.user.clone()));
        self.create_session(&mut effects);
        effects
    }

    /// A person answered the question (`respond`). After a failure greetd has ended the conversation: the prompt stays open, and the
    /// answer is held until the new conversation asks its first question, and never logged.
    pub fn respond(&mut self, value: String) -> Vec<Effect> {
        let mut effects = Vec::new();
        if !self.response_required {
            return effects;
        }
        self.status.clear();
        self.status_is_error = false;
        if self.state == State::Authenticating {
            self.response_required = false;
            self.send(
                Request::PostAuthMessageResponse {
                    response: Some(value),
                },
                &mut effects,
            );
        } else if self.state == State::Inactive && !self.user.is_empty() {
            self.response_required = false;
            self.pending_response = Some(value);
            effects.push(Effect::Biometrics(self.user.clone()));
            self.create_session(&mut effects);
        }
        effects
    }

    /// Ends what is open and forgets what was said (`cancel`).
    pub fn cancel(&mut self) -> Vec<Effect> {
        let mut effects = Vec::new();
        if matches!(self.state, State::Authenticating | State::ReadyToLaunch) {
            self.cancel_session(&mut effects);
        }
        self.forget_held_answer();
        self.response_required = false;
        self.response_visible = false;
        self.prompt.clear();
        self.status.clear();
        self.status_is_error = false;
        effects
    }

    /// The environment the session starts with (`launchEnvironment`). The login screen's wallpaper and bar stay on screen, so the
    /// session must not enter them again.
    pub fn launch_environment(&self) -> Vec<String> {
        let mut environment = vec![
            "XDG_SESSION_TYPE=wayland".to_owned(),
            "BINGUX_CONTINUING=1".to_owned(),
        ];
        if let Some(session) = &self.session {
            if !session.id.is_empty() {
                environment.push(format!("XDG_SESSION_DESKTOP={}", session.id));
            }
            if !session.desktop_names.is_empty() {
                environment.push(format!("XDG_CURRENT_DESKTOP={}", session.desktop_names));
            }
        }
        environment
    }

    /// The exit motion is over (`finish`): the session starts once the choice is written too.
    pub fn finish(&mut self) -> Vec<Effect> {
        if let Handover::Waiting { remembered, .. } = self.handover {
            self.handover = Handover::Waiting {
                exited: true,
                remembered,
            };
        }
        self.launch_when_ready()
    }

    /// The choice was written (`remember`'s exit).
    pub fn remembered(&mut self) -> Vec<Effect> {
        if let Handover::Waiting { exited, .. } = self.handover {
            self.handover = Handover::Waiting {
                exited,
                remembered: true,
            };
        }
        self.launch_when_ready()
    }

    fn launch_when_ready(&mut self) -> Vec<Effect> {
        let mut effects = Vec::new();
        let Handover::Waiting {
            exited: true,
            remembered: true,
        } = self.handover
        else {
            return effects;
        };
        if self.state != State::ReadyToLaunch {
            return effects;
        }
        let Some(session) = self.session.clone() else {
            return effects;
        };
        self.handover = Handover::Sent;
        self.state = State::Launching;
        self.send(
            Request::StartSession {
                cmd: session.command,
                env: self.launch_environment(),
            },
            &mut effects,
        );
        effects
    }

    /// Shows `text` as an error that no conversation caused.
    pub fn fail(&mut self, text: &str) {
        self.set_status(text, true);
    }

    /// greetd took the session, but the greeter's own could not be ended: the screen leaves its spinner and says so.
    pub fn handover_failed(&mut self) {
        self.response_required = false;
        self.set_inactive();
        self.set_status("Could not start the session. Try again.", true);
    }

    /// greetd cannot be spoken to any more: the connection broke, or it was never made.
    pub fn lost(&mut self) {
        self.available = false;
        self.forget_held_answer();
        self.response_visible = false;
        self.response_required = false;
        self.set_inactive();
        self.set_status(
            "Sign-in is not available. Restart the computer and try again.",
            true,
        );
    }

    /// An answer from greetd.
    pub fn on_reply(&mut self, reply: Reply) -> Vec<Effect> {
        let mut effects = Vec::new();
        if self.awaiting.pop_front() == Some(Expect::Dropped) {
            return effects;
        }
        match reply {
            Reply::Success => match self.state {
                State::Authenticating => {
                    self.state = State::ReadyToLaunch;
                    self.ready_to_launch(&mut effects);
                }
                State::Launching => {
                    self.state = State::Launched;
                    effects.push(Effect::EndSession);
                }
                _ => self.cancel_session(&mut effects),
            },
            Reply::Error {
                kind: ErrorKind::Other,
                description,
            } if description == ALREADY_OPEN => {
                // A conversation was open at greetd: cancel it and start this one again.
                self.set_inactive();
                self.awaiting.push_back(Expect::Dropped);
                effects.push(Effect::Send(Request::CancelSession));
                self.create_session(&mut effects);
            }
            Reply::Error {
                kind: ErrorKind::Auth,
                description,
            } => {
                self.auth_failure(&description);
                // greetd ended it; cancelling makes sure of it.
                self.cancel_session(&mut effects);
                self.set_inactive();
            }
            Reply::Error {
                kind: ErrorKind::Other,
                ..
            } => {
                self.response_required = false;
                self.set_status("Could not sign in. Try again.", true);
                // greetd refused something other than a password: release its conversation too.
                self.cancel_session(&mut effects);
            }
            Reply::AuthMessage { kind, text } => self.auth_message(kind, text, &mut effects),
            Reply::Unexpected => {
                effects.push(Effect::Warn(
                    "greetd sent a reply that is not one of its own".to_owned(),
                ));
                self.response_required = false;
                self.set_status("Could not sign in. Try again.", true);
                self.cancel_session(&mut effects);
            }
        }
        effects
    }

    fn auth_message(&mut self, kind: MessageKind, text: String, effects: &mut Vec<Effect>) {
        let required = kind.asks();
        // Only a question decides whether the answer is shown: a message that asks nothing leaves the field as it was.
        if required {
            self.response_visible = kind == MessageKind::Visible;
        }
        if kind == MessageKind::Secret
            && let Some(held) = self.pending_response.take()
        {
            self.response_required = false;
            self.send(
                Request::PostAuthMessageResponse {
                    response: Some(held),
                },
                effects,
            );
            return;
        }
        if required {
            // A visible question is put to the person: the answer held for a password is not for it.
            self.forget_held_answer();
        }
        self.response_required = required;
        if required {
            self.prompt = strip_colon(&text);
            self.prompts += 1;
        } else {
            self.set_status(text, kind == MessageKind::Error);
            // A message that asks nothing is read and answered at once.
            self.send(Request::PostAuthMessageResponse { response: None }, effects);
        }
    }

    /// The conversation ended on a refusal (`onAuthFailure`). The password prompt stays open, masked whatever the last message was;
    /// the next answer opens a new conversation.
    fn auth_failure(&mut self, message: &str) {
        self.forget_held_answer();
        let text =
            if message.is_empty() || message == OLD_FAILURE || message.starts_with(PAM_REFUSAL) {
                "Authentication failed"
            } else {
                message
            };
        self.set_status(text, true);
        self.prompt = "Password".to_owned();
        self.response_visible = false;
        self.response_required = true;
        self.prompts += 1;
    }

    fn ready_to_launch(&mut self, effects: &mut Vec<Effect>) {
        let Some(session) = self
            .session
            .clone()
            .filter(|session| !session.command.is_empty())
        else {
            self.set_status("No session is available to start", true);
            self.cancel_session(effects);
            return;
        };
        self.set_status(format!("Starting {}…", session.shown()), false);
        self.handover = Handover::Waiting {
            exited: false,
            remembered: false,
        };
        effects.push(Effect::Remember {
            user: self.user.clone(),
            session: session.id,
        });
        effects.push(Effect::ExitTimer);
    }
}

/// A prompt without its trailing colon and the spaces after it (`message.replace(/:\s*$/, "")`).
fn strip_colon(text: &str) -> String {
    let without_space = text.trim_end();
    match without_space.strip_suffix(':') {
        Some(rest) if without_space.len() < text.len() || text.ends_with(':') => rest.to_owned(),
        _ => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Session {
        Session {
            id: "gnoblin".to_owned(),
            name: "Gnoblin".to_owned(),
            command: vec!["gnoblin-session".to_owned()],
            desktop_names: "Gnoblin".to_owned(),
        }
    }

    fn ready() -> Auth {
        let mut auth = Auth::new(true);
        auth.set_user("ada");
        auth.session = Some(session());
        auth
    }

    fn message(kind: MessageKind, text: &str) -> Reply {
        Reply::AuthMessage {
            kind,
            text: text.to_owned(),
        }
    }

    fn sent(effects: &[Effect]) -> Vec<Request> {
        effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Send(request) => Some(request.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_prompt_loses_its_trailing_colon_and_the_spaces_after_it() {
        assert_eq!(strip_colon("Password: "), "Password");
        assert_eq!(strip_colon("One-time code:"), "One-time code");
        assert_eq!(strip_colon("Password"), "Password");
        assert_eq!(strip_colon("Password "), "Password ");
        assert_eq!(strip_colon(":"), "");
    }

    #[test]
    fn start_asks_for_the_biometrics_and_opens_a_conversation() {
        let mut auth = ready();
        let effects = auth.start();
        assert_eq!(
            effects,
            [
                Effect::Biometrics("ada".to_owned()),
                Effect::Send(Request::CreateSession {
                    username: "ada".to_owned()
                })
            ]
        );
        assert_eq!(auth.state(), State::Authenticating);
        assert!(
            auth.start().is_empty(),
            "a second start while it is open does nothing"
        );
    }

    #[test]
    fn with_no_socket_the_status_says_that_sign_in_is_not_available() {
        let mut auth = Auth::new(false);
        auth.set_user("ada");
        assert!(auth.start().is_empty());
        assert_eq!(
            auth.status,
            "Sign-in is not available. Restart the computer and try again."
        );
        assert!(auth.status_is_error);
    }

    #[test]
    fn a_secret_message_asks_and_the_answer_goes_to_greetd() {
        let mut auth = ready();
        auth.start();
        assert!(
            auth.on_reply(message(MessageKind::Secret, "Password: "))
                .is_empty()
        );
        assert!(auth.response_required && !auth.response_visible);
        assert_eq!(auth.prompt, "Password");
        assert_eq!(auth.prompts, 1);
        let effects = auth.respond("secret".to_owned());
        assert_eq!(
            sent(&effects),
            [Request::PostAuthMessageResponse {
                response: Some("secret".to_owned())
            }]
        );
        assert!(!auth.response_required);
    }

    #[test]
    fn a_visible_message_shows_the_typed_answer() {
        let mut auth = ready();
        auth.start();
        auth.on_reply(message(MessageKind::Visible, "One-time code:"));
        assert!(auth.response_visible);
        assert_eq!(auth.prompt, "One-time code");
    }

    #[test]
    fn a_message_that_asks_nothing_is_the_status_and_is_answered_at_once() {
        let mut auth = ready();
        auth.start();
        let effects = auth.on_reply(message(
            MessageKind::Error,
            "The account is locked due to 3 failed logins.",
        ));
        assert_eq!(auth.status, "The account is locked due to 3 failed logins.");
        assert!(auth.status_is_error && !auth.response_required);
        assert_eq!(
            sent(&effects),
            [Request::PostAuthMessageResponse { response: None }]
        );
        let effects = auth.on_reply(message(MessageKind::Info, "A code was sent"));
        assert_eq!(auth.status, "A code was sent");
        assert!(!auth.status_is_error);
        assert_eq!(sent(&effects).len(), 1);
    }

    #[test]
    fn a_refusal_shows_greetds_text_keeps_the_prompt_open_and_cancels() {
        let mut auth = ready();
        auth.start();
        auth.on_reply(message(MessageKind::Secret, "Password: "));
        auth.respond("wrong".to_owned());
        let effects = auth.on_reply(Reply::Error {
            kind: ErrorKind::Auth,
            description: "pam_authenticate: AUTH_ERR".to_owned(),
        });
        assert_eq!(auth.status, "Authentication failed");
        assert!(auth.status_is_error);
        assert_eq!(auth.refusals, 1, "the field shakes");
        assert!(auth.response_required, "the prompt stays open");
        assert_eq!(auth.prompt, "Password");
        assert_eq!(auth.state(), State::Inactive);
        assert_eq!(sent(&effects), [Request::CancelSession]);
    }

    #[test]
    fn the_old_failure_text_and_an_empty_one_read_authentication_failed() {
        for text in ["pam_authenticate failed", ""] {
            let mut auth = ready();
            auth.start();
            auth.on_reply(Reply::Error {
                kind: ErrorKind::Auth,
                description: text.to_owned(),
            });
            assert_eq!(auth.status, "Authentication failed");
        }
    }

    #[test]
    fn the_next_answer_after_a_refusal_opens_a_new_conversation_and_is_held_for_its_first_question()
    {
        let mut auth = ready();
        auth.start();
        auth.on_reply(message(MessageKind::Secret, "Password: "));
        auth.respond("wrong".to_owned());
        auth.on_reply(Reply::Error {
            kind: ErrorKind::Auth,
            description: "pam_authenticate: AUTH_ERR".to_owned(),
        });
        let effects = auth.respond("right".to_owned());
        assert_eq!(
            sent(&effects),
            [Request::CreateSession {
                username: "ada".to_owned()
            }],
            "the answer is not sent yet"
        );
        assert!(!auth.status_is_error, "answering clears the refusal");
        // The cancel's own answer comes first: it is not the start of the new conversation.
        assert!(auth.on_reply(Reply::Success).is_empty());
        assert_eq!(auth.state(), State::Authenticating);
        let effects = auth.on_reply(message(MessageKind::Secret, "Password: "));
        assert_eq!(
            sent(&effects),
            [Request::PostAuthMessageResponse {
                response: Some("right".to_owned())
            }],
            "the held answer goes to the first question"
        );
        assert!(!auth.response_required, "the person is not asked again");
    }

    #[test]
    fn the_answer_to_a_cancel_never_reads_as_the_end_of_the_next_conversation() {
        let mut auth = ready();
        auth.start();
        // A person chooses another account before greetd asked anything.
        auth.cancel();
        auth.set_user("bob");
        auth.start();
        // greetd answers in order: the first conversation's question, the cancel, the second's question.
        assert!(
            auth.on_reply(message(MessageKind::Secret, "Password: "))
                .is_empty()
        );
        assert!(
            !auth.response_required,
            "the first conversation's question is dropped"
        );
        assert!(auth.on_reply(Reply::Success).is_empty());
        assert_eq!(
            auth.state(),
            State::Authenticating,
            "the cancel's answer is not a login"
        );
        auth.on_reply(message(MessageKind::Secret, "Password: "));
        assert!(auth.response_required);
    }

    #[test]
    fn credentials_taken_remember_the_choice_and_start_the_session_after_the_exit_and_the_write() {
        let mut auth = ready();
        auth.start();
        auth.on_reply(message(MessageKind::Secret, "Password: "));
        auth.respond("right".to_owned());
        let effects = auth.on_reply(Reply::Success);
        assert_eq!(auth.state(), State::ReadyToLaunch);
        assert_eq!(auth.status, "Starting Gnoblin…");
        assert!(auth.finishing());
        assert_eq!(
            effects,
            [
                Effect::Remember {
                    user: "ada".to_owned(),
                    session: "gnoblin".to_owned()
                },
                Effect::ExitTimer
            ]
        );
        assert!(auth.finish().is_empty(), "the choice is not written yet");
        let effects = auth.remembered();
        assert_eq!(
            sent(&effects),
            [Request::StartSession {
                cmd: vec!["gnoblin-session".to_owned()],
                env: vec![
                    "XDG_SESSION_TYPE=wayland".to_owned(),
                    "BINGUX_CONTINUING=1".to_owned(),
                    "XDG_SESSION_DESKTOP=gnoblin".to_owned(),
                    "XDG_CURRENT_DESKTOP=Gnoblin".to_owned(),
                ]
            }]
        );
        assert_eq!(auth.state(), State::Launching);
        assert_eq!(auth.on_reply(Reply::Success), [Effect::EndSession]);
        assert_eq!(auth.state(), State::Launched);
        assert!(auth.finish().is_empty(), "the session starts once");
    }

    #[test]
    fn the_write_may_finish_before_the_exit_and_the_session_still_starts_once() {
        let mut auth = ready();
        auth.start();
        auth.on_reply(message(MessageKind::Secret, "Password: "));
        auth.respond("right".to_owned());
        auth.on_reply(Reply::Success);
        assert!(auth.remembered().is_empty());
        assert_eq!(sent(&auth.finish()).len(), 1);
        assert!(auth.finish().is_empty());
    }

    #[test]
    fn no_session_to_start_is_said_and_the_conversation_is_cancelled() {
        let mut auth = ready();
        auth.session = None;
        auth.start();
        auth.on_reply(message(MessageKind::Secret, "Password: "));
        auth.respond("right".to_owned());
        let effects = auth.on_reply(Reply::Success);
        assert_eq!(auth.status, "No session is available to start");
        assert!(auth.status_is_error);
        assert_eq!(sent(&effects), [Request::CancelSession]);
        assert_eq!(auth.state(), State::Inactive);
    }

    #[test]
    fn an_error_that_is_not_a_refusal_says_that_sign_in_failed() {
        let mut auth = ready();
        auth.start();
        auth.on_reply(Reply::Error {
            kind: ErrorKind::Other,
            description: "no such user".to_owned(),
        });
        assert_eq!(auth.status, "Could not sign in. Try again.");
        assert!(auth.status_is_error && !auth.response_required);
        assert_eq!(auth.state(), State::Inactive);
    }

    #[test]
    fn a_conversation_that_is_already_open_is_cancelled_and_started_again() {
        let mut auth = ready();
        auth.start();
        let effects = auth.on_reply(Reply::Error {
            kind: ErrorKind::Other,
            description: "a session is already being configured".to_owned(),
        });
        assert_eq!(
            sent(&effects),
            [
                Request::CancelSession,
                Request::CreateSession {
                    username: "ada".to_owned()
                }
            ]
        );
        assert_eq!(auth.state(), State::Authenticating);
        assert!(auth.status.is_empty());
    }

    #[test]
    fn cancel_forgets_what_was_said_and_ends_an_open_conversation() {
        let mut auth = ready();
        auth.start();
        auth.on_reply(message(MessageKind::Secret, "Password: "));
        let effects = auth.cancel();
        assert_eq!(sent(&effects), [Request::CancelSession]);
        assert!(!auth.response_required && auth.prompt.is_empty());
        assert_eq!(auth.state(), State::Inactive);
    }

    #[test]
    fn a_lost_connection_ends_the_conversation_and_says_so() {
        let mut auth = ready();
        auth.start();
        auth.lost();
        assert!(!auth.available());
        assert_eq!(auth.state(), State::Inactive);
        assert!(auth.status_is_error);
        assert!(auth.start().is_empty());
    }

    #[test]
    fn the_hint_names_the_biometrics_the_account_has() {
        let mut auth = ready();
        assert_eq!(auth.status_text(), "Enter your password");
        auth.biometrics("ada", true, false);
        assert_eq!(auth.hint(), "Fingerprint or enter your password");
        auth.biometrics("ada", false, true);
        assert_eq!(auth.hint(), "Face or enter your password");
        auth.biometrics("ada", true, true);
        assert_eq!(auth.hint(), "Face, fingerprint or enter your password");
        auth.biometrics("bob", false, false);
        assert!(auth.fingerprint, "an answer for another account is dropped");
        auth.set_user("bob");
        assert_eq!(auth.hint(), "Enter your password");
    }

    #[test]
    fn a_refusal_shakes_once_for_each_time_the_status_turns_to_an_error() {
        let mut auth = ready();
        auth.set_status("a", true);
        auth.set_status("b", true);
        assert_eq!(auth.refusals, 1);
        auth.set_status("", false);
        auth.set_status("c", true);
        assert_eq!(auth.refusals, 2);
    }
}

#[cfg(test)]
mod echo_and_held_answer_tests {
    use super::*;

    fn open() -> Auth {
        let mut auth = Auth::new(true);
        auth.set_user("ada");
        auth.session = Some(Session {
            id: "gnoblin".to_owned(),
            name: "Gnoblin".to_owned(),
            command: vec!["gnoblin-session".to_owned()],
            desktop_names: "Gnoblin".to_owned(),
        });
        auth.start();
        auth
    }

    fn ask(auth: &mut Auth, kind: MessageKind, text: &str) -> Vec<Effect> {
        auth.on_reply(Reply::AuthMessage {
            kind,
            text: text.to_owned(),
        })
    }

    fn refuse(auth: &mut Auth) -> Vec<Effect> {
        auth.on_reply(Reply::Error {
            kind: ErrorKind::Auth,
            description: "pam_authenticate: AUTH_ERR".to_owned(),
        })
    }

    #[test]
    fn a_message_that_asks_nothing_does_not_show_the_next_answer_and_a_refusal_after_it_keeps_it_masked()
     {
        let mut auth = open();
        ask(
            &mut auth,
            MessageKind::Error,
            "The account is locked due to 3 failed logins.",
        );
        assert!(!auth.response_visible, "an error message asks nothing");
        ask(&mut auth, MessageKind::Info, "Read this");
        assert!(!auth.response_visible);
        refuse(&mut auth);
        assert!(
            auth.response_required,
            "the prompt is open for the next try"
        );
        assert!(
            !auth.response_visible,
            "the retry prompt is the masked password"
        );
    }

    #[test]
    fn a_visible_question_followed_by_a_refusal_leaves_the_retry_masked() {
        let mut auth = open();
        ask(&mut auth, MessageKind::Visible, "Code: ");
        assert!(auth.response_visible);
        refuse(&mut auth);
        assert!(!auth.response_visible);
        assert_eq!(auth.prompt, "Password");
    }

    #[test]
    fn cancel_and_a_lost_connection_reset_the_echo() {
        let mut auth = open();
        ask(&mut auth, MessageKind::Visible, "Code: ");
        auth.cancel();
        assert!(!auth.response_visible);
        let mut auth = open();
        ask(&mut auth, MessageKind::Visible, "Code: ");
        auth.lost();
        assert!(!auth.response_visible);
    }

    #[test]
    fn a_held_password_is_not_the_answer_to_a_visible_question() {
        let mut auth = open();
        ask(&mut auth, MessageKind::Secret, "Password: ");
        auth.respond("wrong".to_owned());
        refuse(&mut auth);
        auth.respond("typed".to_owned());
        auth.on_reply(Reply::Success); // the cancel's own answer
        let effects = ask(&mut auth, MessageKind::Visible, "Code: ");
        assert!(
            !effects.iter().any(|effect| matches!(
                effect,
                Effect::Send(Request::PostAuthMessageResponse { .. })
            )),
            "nothing is posted to a visible question"
        );
        assert!(auth.response_required && auth.response_visible);
        assert_eq!(auth.prompt, "Code");
    }

    #[test]
    fn an_unexpected_reply_clears_the_held_answer_and_a_retry_does_not_replay_it() {
        let mut auth = open();
        ask(&mut auth, MessageKind::Secret, "Password: ");
        auth.respond("wrong".to_owned());
        refuse(&mut auth);
        auth.respond("typed".to_owned());
        let effects = auth.on_reply(Reply::Success); // the cancel's own answer
        assert!(effects.is_empty());
        let effects = auth.on_reply(Reply::Unexpected);
        assert!(
            effects
                .iter()
                .any(|effect| matches!(effect, Effect::Warn(_)))
        );
        assert!(auth.status_is_error && !auth.response_required);
        assert_eq!(auth.state(), State::Inactive);
        auth.start();
        auth.on_reply(Reply::Success); // the cancel's own answer
        let effects = ask(&mut auth, MessageKind::Secret, "Password: ");
        assert!(effects.is_empty(), "the old password is not sent");
        assert!(auth.response_required);
    }

    #[test]
    fn a_refusal_text_that_is_a_pam_error_name_reads_authentication_failed_and_other_texts_stay() {
        for text in [
            "pam_authenticate: USER_UNKNOWN",
            "pam_authenticate: MAXTRIES",
        ] {
            let mut auth = open();
            auth.on_reply(Reply::Error {
                kind: ErrorKind::Auth,
                description: text.to_owned(),
            });
            assert_eq!(auth.status, "Authentication failed");
        }
        let mut auth = open();
        auth.on_reply(Reply::Error {
            kind: ErrorKind::Auth,
            description: "pam_acct_mgmt: ACCT_EXPIRED".to_owned(),
        });
        assert_eq!(auth.status, "pam_acct_mgmt: ACCT_EXPIRED");
    }

    #[test]
    fn an_error_that_is_not_a_refusal_cancels_the_conversation_at_greetd() {
        let mut auth = open();
        let effects = auth.on_reply(Reply::Error {
            kind: ErrorKind::Other,
            description: "no such user".to_owned(),
        });
        assert_eq!(effects, [Effect::Send(Request::CancelSession)]);
    }

    #[test]
    fn debug_does_not_print_a_held_answer() {
        let mut auth = open();
        ask(&mut auth, MessageKind::Secret, "Password: ");
        auth.respond("wrong".to_owned());
        refuse(&mut auth);
        auth.respond("hunter2".to_owned());
        assert!(!format!("{auth:?}").contains("hunter2"));
    }
}
