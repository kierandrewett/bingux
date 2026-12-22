//! What the lock screen knows and what it does next: the authentication state of `LockAuthentication.qml` and the screen's
//! derived flags (`SessionScreen.qml`), as a state machine with no I/O.
//!
//! [`Auth::apply`] takes one [`Event`] (the compositor's lock became secure, a PAM message arrived, a conversation ended) and
//! returns the [`Effect`]s the program must carry out (start a conversation, clear the field, play the exit). Nothing here
//! reads a clock, a socket or a password: a typed secret goes from the field to the conversation without passing through the
//! model, which only learns that a response was sent ([`Auth::responded`]).
//!
//! The model is the same for a PAM conversation run in this process and for any other check that can say the same things
//! (a prompt, a message, a result), so the screen's behaviour is decided here once.

/// The result of a finished PAM conversation, as the QML's `PamResult` sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The credentials were accepted.
    Success,
    /// The module refused them.
    Failed,
    /// The stack gave up after too many tries (`PAM_MAXTRIES`).
    MaxTries,
    /// Anything else the stack answered (an expired account, a missing module).
    Error,
}

/// One message of a conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    /// The text. It is shown as plain text, never as markup.
    pub text: String,
    /// Whether it is an error message (`PAM_ERROR_MSG`).
    pub is_error: bool,
    /// Whether the stack waits for a response (`PAM_PROMPT_ECHO_ON` or `PAM_PROMPT_ECHO_OFF`).
    pub response_required: bool,
    /// Whether the response is shown as it is typed (`PAM_PROMPT_ECHO_ON`).
    pub echo: bool,
}

/// What happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The compositor says the lock covers every output (`true`), or that the lock ended (`false`).
    Secure(bool),
    /// The compositor refused the lock (`finished` before `locked`).
    Refused,
    /// The password conversation wrote a message.
    Message(Message),
    /// The password conversation ended.
    Completed(Outcome),
    /// The password conversation could not run.
    ServiceError,
    /// The fingerprint conversation ended.
    FingerprintCompleted(Outcome),
    /// What the account can authenticate with besides a password, once it is known.
    Biometrics {
        /// An enrolled finger and a PAM stack that reads it.
        fingerprint: bool,
        /// A stack that looks at the face.
        face: bool,
    },
    /// The exit motion ended: the session may be handed back.
    ExitPlayed,
    /// The compositor processed the unlock request (the `wl_display.sync` came back).
    UnlockConfirmed,
    /// The `wl_display.sync` after the unlock failed.
    SyncFailed,
}

/// What the program must do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Start the password conversation.
    StartPassword,
    /// Start the fingerprint conversation.
    StartFingerprint,
    /// Stop the password conversation.
    AbortPassword,
    /// Stop the fingerprint conversation.
    AbortFingerprint,
    /// Empty the response field of every output and give it the keyboard.
    ClearResponse,
    /// Shake the response field: the status just turned to an error.
    Shake,
    /// Play the exit motion, then report [`Event::ExitPlayed`].
    PlayExit,
    /// Send `unlock_and_destroy`, then wait for the compositor's `wl_display.sync` and report [`Event::UnlockConfirmed`].
    Unlock,
    /// End the program.
    Quit,
}

/// How far the lock has come. The only way back is the end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// The lock was asked for and the compositor does not yet cover every output.
    Starting,
    /// Every output is covered: the conversations may run and a success is honoured.
    Secure,
    /// Credentials were accepted and the exit plays. The unlock is not sent yet.
    Leaving,
    /// `unlock_and_destroy` was sent; the program waits for the compositor to confirm it.
    Sent,
    /// The compositor ended the lock, or never granted it.
    Ended,
}

/// The password conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Password {
    /// None runs.
    Idle,
    /// One runs and is not waiting for the user.
    Running,
    /// One waits for a response to this prompt.
    Prompting(Message),
}

/// The line under the name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Status {
    text: String,
    error: bool,
}

/// What the account can authenticate with besides a password.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Biometrics {
    fingerprint: bool,
    face: bool,
}

/// The authentication of one lock: one conversation for the session, not one per output.
#[derive(Clone, Debug)]
pub struct Auth {
    phase: Phase,
    status: Status,
    hint: String,
    password: Password,
    fingerprint_running: bool,
    biometrics: Biometrics,
}

impl Default for Auth {
    fn default() -> Self {
        Self::new()
    }
}

/// The hint shown while there is no message (`LockAuthentication.qml:23`).
pub const HINT_PASSWORD: &str = "Enter your password to unlock";

impl Auth {
    /// The state before the compositor answers the lock request.
    pub fn new() -> Self {
        Self {
            phase: Phase::Starting,
            status: Status::default(),
            hint: HINT_PASSWORD.to_owned(),
            password: Password::Idle,
            fingerprint_running: false,
            biometrics: Biometrics::default(),
        }
    }

    // ---- what the screen shows ------------------------------------------------------------------------------------

    /// The compositor covers every output and no unlock is under way.
    pub fn ready(&self) -> bool {
        self.phase == Phase::Secure
    }

    /// The credentials were accepted: the controls are fading out (`finishing`, `leaving`).
    pub fn leaving(&self) -> bool {
        matches!(self.phase, Phase::Leaving | Phase::Sent)
    }

    /// A prompt is open and the unlock is not under way (`promptOpen`).
    pub fn prompt_open(&self) -> bool {
        matches!(self.password, Password::Prompting(_)) && !self.leaving()
    }

    /// A response may be sent (`canSubmit`, for an interactive output).
    pub fn can_submit(&self) -> bool {
        self.ready() && self.prompt_open()
    }

    /// The line under the name: the status, else the hint (`statusText`).
    pub fn status_text(&self) -> &str {
        if self.status.text.is_empty() {
            &self.hint
        } else {
            &self.status.text
        }
    }

    /// Whether the status line is an error (`statusIsError`).
    pub fn status_is_error(&self) -> bool {
        self.status.error
    }

    /// The placeholder of the field: the open prompt, else the word "Password" (`promptText`).
    pub fn prompt_text(&self) -> &str {
        match &self.password {
            Password::Prompting(prompt) if !self.leaving() && !prompt.text.is_empty() => {
                &prompt.text
            }
            _ => "Password",
        }
    }

    /// Whether the response is shown as it is typed (`echoVisible`).
    pub fn echo_visible(&self) -> bool {
        matches!(&self.password, Password::Prompting(prompt) if prompt.echo)
    }

    /// Whether "Try again" shows (`showRetry`).
    pub fn show_retry(&self) -> bool {
        self.ready() && self.password == Password::Idle
    }

    /// Whether the password conversation runs.
    pub fn password_active(&self) -> bool {
        self.password != Password::Idle
    }

    /// Whether a fingerprint conversation runs.
    pub fn fingerprint_active(&self) -> bool {
        self.fingerprint_running
    }

    // ---- what happens ---------------------------------------------------------------------------------------------

    /// Starts the conversation if the lock is secure and none runs (`start()`). Also what "Try again" does.
    pub fn start(&mut self) -> Vec<Effect> {
        let mut effects = Vec::new();
        if self.phase != Phase::Secure || self.password != Password::Idle {
            return effects;
        }
        self.status = Status::default();
        self.password = Password::Running;
        effects.push(Effect::StartPassword);
        if self.biometrics.fingerprint && !self.fingerprint_running {
            self.fingerprint_running = true;
            effects.push(Effect::StartFingerprint);
        }
        effects
    }

    /// A response went to the conversation: the prompt is answered and the field waits for the next message.
    pub fn responded(&mut self) {
        if matches!(self.password, Password::Prompting(_)) {
            self.password = Password::Running;
        }
    }

    /// Sets the status and shakes the field when it just turned into an error.
    fn say(&mut self, text: &str, error: bool, effects: &mut Vec<Effect>) {
        if error && !self.status.error {
            effects.push(Effect::Shake);
        }
        self.status = Status {
            text: text.to_owned(),
            error,
        };
    }

    /// Credentials accepted: stop the conversations and play the exit (`unlock()`).
    fn unlock(&mut self, effects: &mut Vec<Effect>) {
        self.phase = Phase::Leaving;
        self.status = Status {
            text: "Unlocking…".to_owned(),
            error: false,
        };
        if self.password != Password::Idle {
            self.password = Password::Idle;
            effects.push(Effect::AbortPassword);
        }
        if self.fingerprint_running {
            self.fingerprint_running = false;
            effects.push(Effect::AbortFingerprint);
        }
        effects.push(Effect::PlayExit);
    }

    fn update_hint(&mut self) {
        self.hint = match (self.biometrics.fingerprint, self.biometrics.face) {
            (true, true) => "Face, fingerprint or enter your password",
            (true, false) => "Fingerprint or enter your password",
            (false, true) => "Face or enter your password",
            (false, false) => HINT_PASSWORD,
        }
        .to_owned();
    }

    /// Takes one event and returns what to do about it.
    pub fn apply(&mut self, event: Event) -> Vec<Effect> {
        let mut effects = Vec::new();
        match event {
            Event::Secure(true) => {
                if self.phase == Phase::Starting {
                    self.phase = Phase::Secure;
                    effects = self.start();
                }
            }
            Event::Secure(false) | Event::Refused => {
                // The compositor ended the lock or never gave it (LockShell.qml:63-76). An unlock this program sent
                // ends the program after the compositor's confirmation instead.
                if !self.leaving() && self.phase != Phase::Ended {
                    self.phase = Phase::Ended;
                    effects.push(Effect::Quit);
                }
            }
            Event::Message(message) => {
                self.say(&message.text, message.is_error, &mut effects);
                if message.response_required {
                    self.password = Password::Prompting(message);
                    effects.push(Effect::ClearResponse);
                } else if self.password != Password::Idle {
                    self.password = Password::Running;
                }
            }
            Event::Completed(outcome) => {
                self.password = Password::Idle;
                if self.leaving() {
                    return effects;
                }
                match outcome {
                    Outcome::Success if self.phase == Phase::Secure => self.unlock(&mut effects),
                    Outcome::Success => self.say(
                        "Could not unlock the screen. Try again.",
                        true,
                        &mut effects,
                    ),
                    Outcome::MaxTries => {
                        self.say("Too many authentication attempts", true, &mut effects);
                        effects.push(Effect::ClearResponse);
                    }
                    Outcome::Failed | Outcome::Error => {
                        self.say("Authentication failed", true, &mut effects);
                        effects.push(Effect::ClearResponse);
                    }
                }
            }
            Event::ServiceError => {
                self.password = Password::Idle;
                self.say("Authentication service error", true, &mut effects);
            }
            Event::FingerprintCompleted(outcome) => {
                self.fingerprint_running = false;
                if self.leaving() {
                    return effects;
                }
                if outcome == Outcome::Success && self.phase == Phase::Secure {
                    self.unlock(&mut effects);
                } else if outcome != Outcome::MaxTries
                    && self.phase == Phase::Secure
                    && self.password != Password::Idle
                {
                    // Let the user try a finger again without touching the password conversation.
                    self.fingerprint_running = true;
                    effects.push(Effect::StartFingerprint);
                }
            }
            Event::Biometrics { fingerprint, face } => {
                self.biometrics = Biometrics { fingerprint, face };
                self.update_hint();
                if fingerprint && self.phase == Phase::Secure && !self.fingerprint_running {
                    self.fingerprint_running = true;
                    effects.push(Effect::StartFingerprint);
                }
            }
            Event::ExitPlayed => {
                if self.phase == Phase::Leaving {
                    self.phase = Phase::Sent;
                    effects.push(Effect::Unlock);
                }
            }
            Event::UnlockConfirmed => {
                if self.phase == Phase::Sent {
                    self.phase = Phase::Ended;
                    effects.push(Effect::Quit);
                }
            }
            Event::SyncFailed => {
                if self.phase == Phase::Sent {
                    self.status = Status {
                        text: "Unlock request sent; waiting for the compositor".to_owned(),
                        error: true,
                    };
                }
            }
        }
        effects
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prompt(text: &str, echo: bool) -> Event {
        Event::Message(Message {
            text: text.to_owned(),
            is_error: false,
            response_required: true,
            echo,
        })
    }

    fn secure() -> Auth {
        let mut auth = Auth::new();
        let effects = auth.apply(Event::Secure(true));
        assert_eq!(effects, [Effect::StartPassword]);
        auth
    }

    #[test]
    fn nothing_starts_before_the_lock_is_secure() {
        let mut auth = Auth::new();
        assert!(auth.start().is_empty());
        assert!(!auth.ready());
        assert!(!auth.can_submit());
        assert_eq!(auth.status_text(), HINT_PASSWORD);
        assert_eq!(auth.prompt_text(), "Password");
    }

    #[test]
    fn a_secure_lock_starts_one_conversation_and_not_a_second() {
        let mut auth = secure();
        assert!(
            auth.start().is_empty(),
            "a running conversation is not started again"
        );
        assert!(auth.password_active());
    }

    #[test]
    fn a_prompt_opens_the_field_and_names_itself() {
        let mut auth = secure();
        let effects = auth.apply(prompt("Password:", false));
        assert_eq!(effects, [Effect::ClearResponse]);
        assert!(auth.can_submit());
        assert_eq!(auth.status_text(), "Password:");
        assert_eq!(auth.prompt_text(), "Password:");
        assert!(!auth.echo_visible());
        assert!(!auth.show_retry());
    }

    #[test]
    fn an_echoed_prompt_shows_what_is_typed() {
        let mut auth = secure();
        auth.apply(prompt("Code:", true));
        assert!(auth.echo_visible());
        assert_eq!(auth.prompt_text(), "Code:");
    }

    #[test]
    fn answering_closes_the_prompt_until_the_next_message() {
        let mut auth = secure();
        auth.apply(prompt("Password:", false));
        auth.responded();
        assert!(!auth.can_submit());
        assert_eq!(auth.prompt_text(), "Password");
        assert_eq!(
            auth.status_text(),
            "Password:",
            "the status keeps the last message"
        );
        auth.apply(prompt("Code:", true));
        assert!(auth.can_submit());
    }

    #[test]
    fn a_refusal_shakes_once_and_offers_a_retry() {
        let mut auth = secure();
        auth.apply(prompt("Password:", false));
        auth.responded();
        let effects = auth.apply(Event::Completed(Outcome::Failed));
        assert_eq!(effects, [Effect::Shake, Effect::ClearResponse]);
        assert_eq!(auth.status_text(), "Authentication failed");
        assert!(auth.status_is_error());
        assert!(auth.show_retry());
        assert!(!auth.can_submit());
    }

    #[test]
    fn an_error_that_is_already_showing_does_not_shake_again() {
        let mut auth = secure();
        auth.apply(prompt("Password:", false));
        auth.responded();
        auth.apply(Event::Completed(Outcome::Failed));
        // The same error again (a retry that fails before its status was reset) does not turn the flag on, so no shake.
        let effects = auth.apply(Event::Message(Message {
            text: "Account locked".to_owned(),
            is_error: true,
            response_required: false,
            echo: false,
        }));
        assert!(!effects.contains(&Effect::Shake));
    }

    #[test]
    fn trying_again_resets_the_status_and_starts_again() {
        let mut auth = secure();
        auth.apply(prompt("Password:", false));
        auth.responded();
        auth.apply(Event::Completed(Outcome::Failed));
        let effects = auth.start();
        assert_eq!(effects, [Effect::StartPassword]);
        assert!(!auth.status_is_error());
        assert_eq!(auth.status_text(), HINT_PASSWORD);
        let effects = auth.apply(prompt("Password:", false));
        assert_eq!(effects, [Effect::ClearResponse]);
        assert!(!effects.contains(&Effect::Shake));
    }

    #[test]
    fn too_many_tries_has_its_own_words() {
        let mut auth = secure();
        auth.apply(Event::Completed(Outcome::MaxTries));
        assert_eq!(auth.status_text(), "Too many authentication attempts");
        assert!(auth.status_is_error());
    }

    #[test]
    fn a_failing_service_says_so() {
        let mut auth = secure();
        let effects = auth.apply(Event::ServiceError);
        assert_eq!(effects, [Effect::Shake]);
        assert_eq!(auth.status_text(), "Authentication service error");
        assert!(auth.show_retry());
    }

    #[test]
    fn a_success_plays_the_exit_and_unlocks_only_after_it() {
        let mut auth = secure();
        auth.apply(prompt("Password:", false));
        auth.responded();
        let effects = auth.apply(Event::Completed(Outcome::Success));
        assert_eq!(effects, [Effect::PlayExit]);
        assert!(auth.leaving());
        assert_eq!(auth.status_text(), "Unlocking…");
        assert!(!auth.status_is_error());
        assert!(!auth.can_submit());
        assert_eq!(auth.apply(Event::ExitPlayed), [Effect::Unlock]);
        assert!(
            auth.apply(Event::ExitPlayed).is_empty(),
            "the unlock is sent once"
        );
        assert_eq!(auth.apply(Event::UnlockConfirmed), [Effect::Quit]);
    }

    #[test]
    fn a_success_on_a_lock_that_is_not_secure_unlocks_nothing() {
        let mut auth = secure();
        auth.apply(Event::Secure(false));
        let effects = auth.apply(Event::Completed(Outcome::Success));
        assert!(!effects.contains(&Effect::PlayExit));
        assert_eq!(
            auth.status_text(),
            "Could not unlock the screen. Try again."
        );
        assert!(auth.status_is_error());
        assert!(!auth.leaving());
    }

    #[test]
    fn the_unlock_is_never_sent_without_a_success() {
        let mut auth = secure();
        assert!(auth.apply(Event::ExitPlayed).is_empty());
        auth.apply(Event::Completed(Outcome::Failed));
        assert!(auth.apply(Event::ExitPlayed).is_empty());
        assert!(auth.apply(Event::UnlockConfirmed).is_empty());
    }

    #[test]
    fn a_failed_sync_keeps_the_program_alive_and_says_why() {
        let mut auth = secure();
        auth.apply(Event::Completed(Outcome::Success));
        auth.apply(Event::ExitPlayed);
        assert!(auth.apply(Event::SyncFailed).is_empty());
        assert_eq!(
            auth.status_text(),
            "Unlock request sent; waiting for the compositor"
        );
        assert!(auth.status_is_error());
    }

    #[test]
    fn a_lock_the_compositor_ends_ends_the_program() {
        let mut auth = secure();
        assert_eq!(auth.apply(Event::Secure(false)), [Effect::Quit]);
    }

    #[test]
    fn a_lock_that_never_became_secure_ends_the_program() {
        let mut auth = Auth::new();
        assert_eq!(auth.apply(Event::Refused), [Effect::Quit]);
    }

    #[test]
    fn the_end_of_our_own_lock_is_not_a_compositor_end() {
        let mut auth = secure();
        auth.apply(Event::Completed(Outcome::Success));
        auth.apply(Event::ExitPlayed);
        assert!(
            auth.apply(Event::Secure(false)).is_empty(),
            "the unlock path quits after the sync, not here"
        );
    }

    #[test]
    fn a_finger_unlocks_and_stops_the_password_conversation() {
        let mut auth = Auth::new();
        auth.apply(Event::Biometrics {
            fingerprint: true,
            face: false,
        });
        assert_eq!(auth.status_text(), "Fingerprint or enter your password");
        let effects = auth.apply(Event::Secure(true));
        assert_eq!(effects, [Effect::StartPassword, Effect::StartFingerprint]);
        let effects = auth.apply(Event::FingerprintCompleted(Outcome::Success));
        assert_eq!(effects, [Effect::AbortPassword, Effect::PlayExit]);
    }

    #[test]
    fn a_finger_that_fails_is_tried_again_while_the_password_conversation_runs() {
        let mut auth = Auth::new();
        auth.apply(Event::Biometrics {
            fingerprint: true,
            face: true,
        });
        assert_eq!(
            auth.status_text(),
            "Face, fingerprint or enter your password"
        );
        auth.apply(Event::Secure(true));
        assert_eq!(
            auth.apply(Event::FingerprintCompleted(Outcome::Failed)),
            [Effect::StartFingerprint]
        );
        assert!(
            auth.apply(Event::FingerprintCompleted(Outcome::MaxTries))
                .is_empty()
        );
        assert!(!auth.fingerprint_active());
    }

    #[test]
    fn biometrics_found_after_the_lock_is_secure_start_the_finger() {
        let mut auth = secure();
        let effects = auth.apply(Event::Biometrics {
            fingerprint: true,
            face: false,
        });
        assert_eq!(effects, [Effect::StartFingerprint]);
    }

    #[test]
    fn the_hint_names_what_the_account_has() {
        let mut auth = Auth::new();
        auth.apply(Event::Biometrics {
            fingerprint: false,
            face: true,
        });
        assert_eq!(auth.status_text(), "Face or enter your password");
        auth.apply(Event::Biometrics {
            fingerprint: false,
            face: false,
        });
        assert_eq!(auth.status_text(), HINT_PASSWORD);
    }
}
