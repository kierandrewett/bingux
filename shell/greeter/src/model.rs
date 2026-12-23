//! What the greeter knows: the accounts bsm published, the selected one, the launch in flight and the conversation, as plain
//! data with no I/O (`greeter/BsmGreeterModel.qml`).
//!
//! The model decides nothing about the session. It validates what arrives from bsm (image paths must lie under the greeter
//! cache, appearance fields are whitelisted, progress models are shape-checked) and holds the result. [`crate::machine::Machine`]
//! feeds it and acts on it; the screen only reads it. A typed answer is never stored here.

use std::path::{Path, PathBuf};

use bsm_proto::control::PromptKind;
use bsm_proto::error::ErrorCode;
use bsm_proto::progress::ProgressModel;
use bsm_proto::state::{AuthIntent, OperationPhase, PowerAction, TransitionKind};
use serde_json::Value;

/// What the account list says about an account's session (`auth/Availability.js`). The label always comes from bsm's report of
/// the real session: nothing is inferred from a cached profile, and an unknown value reads as unavailable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Availability {
    NotSignedIn,
    Starting,
    RunningLocked,
    RunningForeground,
    Unavailable,
}

impl Availability {
    /// The protocol's name of the state; anything else is [`Availability::Unavailable`].
    pub fn parse(value: &str) -> Self {
        match value {
            "not_signed_in" => Self::NotSignedIn,
            "starting" => Self::Starting,
            "running_locked" => Self::RunningLocked,
            "running_foreground" => Self::RunningForeground,
            _ => Self::Unavailable,
        }
    }

    /// What a row says.
    pub fn label(self) -> &'static str {
        match self {
            Self::NotSignedIn => "Not signed in",
            Self::Starting => "Starting",
            Self::RunningLocked => "Running, locked",
            Self::RunningForeground => "Running",
            Self::Unavailable => "Unavailable",
        }
    }

    /// The account can be chosen to sign in or resume.
    pub fn selectable(self) -> bool {
        matches!(
            self,
            Self::NotSignedIn | Self::RunningLocked | Self::RunningForeground
        )
    }

    /// A session exists, so choosing the account resumes it and does not start a new one.
    pub fn has_session(self) -> bool {
        matches!(
            self,
            Self::RunningLocked | Self::RunningForeground | Self::Starting
        )
    }

    /// The name the state file gives it.
    pub fn name(self) -> &'static str {
        match self {
            Self::NotSignedIn => "not_signed_in",
            Self::Starting => "starting",
            Self::RunningLocked => "running_locked",
            Self::RunningForeground => "running_foreground",
            Self::Unavailable => "unavailable",
        }
    }
}

/// An account's clock format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockFormat {
    /// The locale's.
    Auto,
    /// `h:mm` and AM or PM.
    Twelve,
    /// `HH:mm`.
    TwentyFour,
}

/// The visual settings an account may bring, whitelisted (`auth/AuthTheme.qml:51-62`): anything of another shape is the default.
#[derive(Clone, Debug, PartialEq)]
pub struct Appearance {
    /// The light colour scheme (the default is dark).
    pub light: bool,
    /// `#rrggbb`, as three bytes.
    pub accent: Option<[u8; 3]>,
    /// The clock's format.
    pub clock: ClockFormat,
    /// The account asks for no motion.
    pub reduce_motion: bool,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            light: false,
            accent: None,
            clock: ClockFormat::Auto,
            reduce_motion: false,
        }
    }
}

impl Appearance {
    /// What `value` (an account's `appearance` record) says; the defaults for what is missing or of another shape.
    pub fn normalise(value: Option<&Value>) -> Self {
        let Some(record) = value.and_then(Value::as_object) else {
            return Self::default();
        };
        Self {
            light: record.get("color_scheme").and_then(Value::as_str) == Some("light"),
            accent: record
                .get("accent")
                .and_then(Value::as_str)
                .and_then(parse_accent),
            clock: match record.get("clock_format").and_then(Value::as_str) {
                Some("12h") => ClockFormat::Twelve,
                Some("24h") => ClockFormat::TwentyFour,
                _ => ClockFormat::Auto,
            },
            reduce_motion: record.get("reduce_motion").and_then(Value::as_bool) == Some(true),
        }
    }
}

/// `#rrggbb` (any case) as bytes.
fn parse_accent(text: &str) -> Option<[u8; 3]> {
    let digits = text.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

/// One account as the greeter shows it (`BsmGreeterModel.normaliseUser`).
#[derive(Clone, Debug, PartialEq)]
pub struct User {
    pub uid: u32,
    pub user_name: String,
    pub display_name: String,
    /// The picture, a file under the greeter cache; none when the account opted out of personal images.
    pub avatar: Option<PathBuf>,
    pub avatar_rev: u64,
    /// The wallpaper, likewise.
    pub wallpaper: Option<PathBuf>,
    pub wallpaper_rev: u64,
    pub appearance: Appearance,
    pub availability: Availability,
}

/// Where the conversation stands (`BsmGreeterModel.phase`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Nothing is asked.
    Idle,
    /// `begin_auth` was sent and bsm has not answered.
    Waiting,
    /// A prompt that takes an answer is open.
    Prompting,
    /// The answer was sent.
    Verifying,
    /// The answer was accepted and bsm is signing in.
    SigningIn,
}

impl Phase {
    /// The name the state file gives it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Waiting => "waiting",
            Self::Prompting => "prompting",
            Self::Verifying => "verifying",
            Self::SigningIn => "signing_in",
        }
    }
}

/// Whether the screen is the login screen or the lock screen of a running session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Login,
    Unlock,
}

/// The launch of the session in flight, as the greeter tracks it.
#[derive(Clone, Debug, PartialEq)]
pub struct Launch {
    pub model: ProgressModel,
}

impl Launch {
    /// `session:generation`, what two models of one launch share.
    pub fn key(&self) -> (String, u64) {
        (self.model.session.clone(), self.model.generation)
    }
}

/// The reason an operation gave, in words (`BsmGreeterModel.reasonText`).
pub fn reason_text(code: &str) -> String {
    match code {
        "unauthorised" => "not allowed".to_owned(),
        "inhibited" => "an application is blocking it".to_owned(),
        "busy" => "bsm is busy".to_owned(),
        "shutdown_rejected" => "the system refused".to_owned(),
        "timeout" => "it took too long".to_owned(),
        "transition_interrupted" => "interrupted".to_owned(),
        other => other.replace('_', " "),
    }
}

/// What a failed conversation says (`BsmGreeterModel.authErrorText`): bsm's own text when it sent one, else a sentence for the
/// code.
pub fn auth_error_text(code: Option<ErrorCode>, message: &str) -> String {
    if !message.is_empty() {
        return message.to_owned();
    }
    match code {
        Some(ErrorCode::Timeout) => "Authentication timed out",
        Some(ErrorCode::HelperFailure) => "The authentication service is unavailable",
        Some(ErrorCode::Unauthorised) => "This account cannot sign in here",
        Some(ErrorCode::Busy) => "bsm is busy, try again",
        _ => "Authentication failed",
    }
    .to_owned()
}

/// A path from bsm: absolute, under the greeter's cache, with no parent segments and none of the characters a URL would read
/// differently (`BsmGreeterModel.imageUrl`).
pub fn image_path(cache: &Path, raw: Option<&str>) -> Option<PathBuf> {
    let path = raw?;
    if path.is_empty() || !path.starts_with(&cache_prefix(cache)) {
        return None;
    }
    let bad = path.contains("/../")
        || path.ends_with("/..")
        || path.contains('\0')
        || path.contains('?')
        || path.contains('#');
    (!bad).then(|| PathBuf::from(path))
}

/// The cache directory as a prefix that ends in a slash.
fn cache_prefix(cache: &Path) -> String {
    let text = cache.to_string_lossy();
    if text.ends_with('/') {
        text.into_owned()
    } else {
        format!("{text}/")
    }
}

/// The whole of what the greeter shows, as one value.
#[derive(Clone, Debug)]
pub struct Model {
    cache: PathBuf,

    // The connection to bsm.
    pub connected: bool,
    pub synced: bool,
    pub fatal_error: String,

    // The applied snapshot.
    pub revision: Option<u64>,
    pub mode: Mode,
    pub unlock_uid: Option<u32>,
    pub selected_uid: Option<u32>,
    pub users: Vec<User>,
    pub hostname: String,
    pub reduce_motion: bool,

    // The launch in flight, and the one the person left.
    pub progress: Option<Launch>,
    pub dismissed_launch: Option<(String, u64)>,

    // The conversation.
    pub phase: Phase,
    pub auth_uid: Option<u32>,
    pub challenge_id: u64,
    pub prompt_kind: Option<PromptKind>,
    pub prompt_text: String,
    pub status_text: String,
    pub status_is_error: bool,

    // Stop animating once bsm moves the greeter away.
    pub handed_over: bool,
    pub signing_in_settled: bool,

    /// The last pointer gesture the screen saw, for the state file.
    pub gesture: String,

    // Power and other operations.
    pub power_action: Option<PowerAction>,
    pub operation_id: u64,
    pub operation_kind: Option<TransitionKind>,
    pub operation_phase: Option<OperationPhase>,
    pub operation_reason: String,
}

impl Model {
    /// An empty model; `cache` is the directory images may come from.
    pub fn new(cache: PathBuf) -> Self {
        Self {
            cache,
            connected: false,
            synced: false,
            fatal_error: String::new(),
            revision: None,
            mode: Mode::Login,
            unlock_uid: None,
            selected_uid: None,
            users: Vec::new(),
            hostname: String::new(),
            reduce_motion: false,
            progress: None,
            dismissed_launch: None,
            phase: Phase::Idle,
            auth_uid: None,
            challenge_id: 0,
            prompt_kind: None,
            prompt_text: String::new(),
            status_text: String::new(),
            status_is_error: false,
            handed_over: false,
            signing_in_settled: false,
            gesture: String::new(),
            power_action: None,
            operation_id: 0,
            operation_kind: None,
            operation_phase: None,
            operation_reason: String::new(),
        }
    }

    /// The account whose identity is shown.
    pub fn selected_user(&self) -> Option<&User> {
        let uid = self.selected_uid?;
        self.users.iter().find(|user| user.uid == uid)
    }

    /// The owner of the locked session.
    pub fn unlock_user(&self) -> Option<&User> {
        let uid = self.unlock_uid?;
        self.users.iter().find(|user| user.uid == uid)
    }

    /// The screen is the lock screen of a running session.
    pub fn unlock_mode(&self) -> bool {
        self.mode == Mode::Unlock
    }

    /// bsm answers busy while a lock or switch fade runs, so the list waits for it. Only a transition that is really running
    /// counts: bsm also keeps an operation in `requested` or `authorising` for as long as the sign-in conversation waits for the
    /// password, and that must not hide the button.
    pub fn transition_running(&self) -> bool {
        self.operation_id != 0
            && matches!(
                self.operation_phase,
                Some(
                    OperationPhase::Preparing
                        | OperationPhase::Animating
                        | OperationPhase::Committed
                )
            )
    }

    pub fn can_switch_user(&self) -> bool {
        self.synced
            && self.users.len() > 1
            && !self.show_progress()
            && !self.signing_in()
            && !self.transition_running()
    }

    /// The launch is on screen: there is one and the person has not left it.
    pub fn show_progress(&self) -> bool {
        match &self.progress {
            Some(launch) => self.dismissed_launch.as_ref() != Some(&launch.key()),
            None => false,
        }
    }

    /// The launch failed.
    pub fn launch_failed(&self) -> bool {
        self.progress
            .as_ref()
            .is_some_and(|launch| launch.model.failure.is_some())
    }

    pub fn signing_in(&self) -> bool {
        self.phase == Phase::SigningIn
    }

    /// A prompt that takes an answer is open.
    pub fn prompt_open(&self) -> bool {
        self.phase == Phase::Prompting
            && matches!(
                self.prompt_kind,
                Some(PromptKind::Secret | PromptKind::Visible)
            )
    }

    /// bsm or the greeter is working: the ring shows.
    pub fn busy(&self) -> bool {
        matches!(
            self.phase,
            Phase::Verifying | Phase::SigningIn | Phase::Waiting
        )
    }

    /// Nothing on the greeter should animate any more: bsm is moving it (or has moved it away) after our sign-in, or the
    /// selected account's session is already the foreground one. The greeter is then usually hidden beneath a desktop, and
    /// continuous animation would burn CPU for nothing.
    pub fn quiet(&self) -> bool {
        self.handed_over
            || (self.signing_in() && self.signing_in_settled)
            || self
                .selected_user()
                .is_some_and(|user| user.availability == Availability::RunningForeground)
    }

    fn operation_in(&self, phases: &[OperationPhase]) -> bool {
        self.operation_id != 0
            && self
                .operation_phase
                .is_some_and(|phase| phases.contains(&phase))
    }

    /// An operation is under way.
    pub fn operation_active(&self) -> bool {
        self.operation_in(&[
            OperationPhase::Requested,
            OperationPhase::Authorising,
            OperationPhase::Preparing,
            OperationPhase::Animating,
            OperationPhase::Committed,
        ])
    }

    /// A power request that has not yet been carried out can be cancelled.
    pub fn operation_cancellable(&self) -> bool {
        self.power_action.is_some()
            && self.operation_in(&[
                OperationPhase::Requested,
                OperationPhase::Authorising,
                OperationPhase::Preparing,
            ])
    }

    pub fn power_active(&self) -> bool {
        self.power_action.is_some() && self.operation_active()
    }

    pub fn can_authenticate(&self) -> bool {
        self.synced
            && self.connected
            && self
                .selected_user()
                .is_some_and(|user| user.availability.selectable())
            && !self.show_progress()
            && !self.signing_in()
            && !self.power_active()
    }

    pub fn can_submit(&self) -> bool {
        self.prompt_open() && self.connected && !self.power_active()
    }

    pub fn can_retry(&self) -> bool {
        self.can_authenticate() && self.phase == Phase::Idle
    }

    /// What the next conversation is for (`BsmGreeterModel.intent`).
    pub fn intent(&self) -> AuthIntent {
        let Some(user) = self.selected_user() else {
            return AuthIntent::Login;
        };
        if self.unlock_mode() && self.selected_uid == self.unlock_uid {
            return AuthIntent::Unlock;
        }
        if user.availability.has_session() || self.unlock_mode() {
            AuthIntent::Switch
        } else {
            AuthIntent::Login
        }
    }

    /// What the status line says when nothing else does (`BsmGreeterModel.hint`).
    pub fn hint(&self) -> &'static str {
        if !self.connected {
            return "Waiting for the session manager";
        }
        if !self.synced {
            return "Starting";
        }
        let Some(user) = self.selected_user() else {
            return if self.users.is_empty() {
                "No accounts are available"
            } else {
                "Choose an account"
            };
        };
        if !user.availability.selectable() {
            return if user.availability == Availability::Starting {
                "This account is starting"
            } else {
                "This account is unavailable"
            };
        }
        if self.intent() == AuthIntent::Unlock {
            "Enter your password to unlock"
        } else {
            "Enter your password to sign in"
        }
    }

    /// What a power request in flight says (`BsmGreeterModel.powerText`).
    pub fn power_text(&self) -> String {
        let verb = match self.power_action {
            Some(PowerAction::Reboot) => "Restarting",
            Some(PowerAction::PowerOff) => "Shutting down",
            _ => "Suspending",
        };
        match self.operation_phase {
            Some(OperationPhase::Failed) => {
                if self.operation_reason.is_empty() {
                    "Could not complete this request".to_owned()
                } else {
                    format!(
                        "Could not complete this request: {}",
                        reason_text(&self.operation_reason)
                    )
                }
            }
            Some(OperationPhase::Cancelled) => "Cancelled".to_owned(),
            _ => format!("{verb}\u{2026}"),
        }
    }

    /// What the status line says, first match wins: a fatal error, a power request, the sign-in, a conversation message, the
    /// hint (`BsmGreeterModel.statusLine`).
    pub fn status_line(&self) -> String {
        if !self.fatal_error.is_empty() {
            return self.fatal_error.clone();
        }
        if self.power_action.is_some()
            && self
                .operation_phase
                .is_some_and(|phase| phase != OperationPhase::Completed)
        {
            return self.power_text();
        }
        if self.signing_in() {
            return "Signing in\u{2026}".to_owned();
        }
        if !self.status_text.is_empty() {
            return self.status_text.clone();
        }
        self.hint().to_owned()
    }

    /// Whether [`status_line`](Self::status_line) is an error, in the danger ink.
    pub fn status_line_is_error(&self) -> bool {
        !self.fatal_error.is_empty()
            || (self.power_action.is_some() && self.operation_phase == Some(OperationPhase::Failed))
            || (!self.signing_in() && !self.status_text.is_empty() && self.status_is_error)
    }

    /// The word in the empty field: the prompt without its trailing colons and spaces, or "Password".
    pub fn prompt_placeholder(&self) -> String {
        if !self.prompt_open() || self.prompt_text.is_empty() {
            return "Password".to_owned();
        }
        let trimmed = self
            .prompt_text
            .trim_end_matches(|character: char| character.is_whitespace() || character == ':');
        if trimmed.is_empty() {
            "Password".to_owned()
        } else {
            trimmed.to_owned()
        }
    }

    /// What the account chose to be shown, and what the picker offers.
    pub fn wallpaper(&self) -> Option<&Path> {
        self.selected_user()?.wallpaper.as_deref()
    }

    /// The picture of the selected account.
    pub fn avatar(&self) -> Option<&Path> {
        self.selected_user()?.avatar.as_deref()
    }

    /// A user record from a snapshot, or `None` for one of another shape (`BsmGreeterModel.normaliseUser`).
    pub fn normalise_user(&self, raw: &Value) -> Option<User> {
        let record = raw.as_object()?;
        let uid = u32::try_from(record.get("uid")?.as_u64()?).ok()?;
        let user_name = record.get("user_name")?.as_str()?.to_owned();
        let personal = record.get("show_personal_images").and_then(Value::as_bool) != Some(false);
        let revision = |key: &str| record.get(key).and_then(Value::as_u64).unwrap_or(0);
        let image = |key: &str| {
            if personal {
                image_path(&self.cache, record.get(key).and_then(Value::as_str))
            } else {
                None
            }
        };
        let display_name = match record.get("display_name").and_then(Value::as_str) {
            Some(name) if !name.is_empty() => name.to_owned(),
            _ => user_name.clone(),
        };
        Some(User {
            uid,
            user_name,
            display_name,
            avatar: image("avatar_path"),
            avatar_rev: revision("avatar_rev"),
            wallpaper: image("wallpaper_path"),
            wallpaper_rev: revision("wallpaper_rev"),
            appearance: Appearance::normalise(record.get("appearance")),
            availability: record
                .get("availability")
                .and_then(Value::as_str)
                .map_or(Availability::Unavailable, Availability::parse),
        })
    }

    /// Forgets the conversation and anything typed into it.
    pub fn reset_conversation(&mut self) {
        self.phase = Phase::Idle;
        self.auth_uid = None;
        self.challenge_id = 0;
        self.prompt_kind = None;
        self.prompt_text.clear();
        self.status_text.clear();
        self.status_is_error = false;
    }

    /// Forgets the power request and the operation.
    pub fn clear_operation(&mut self) {
        self.power_action = None;
        self.operation_id = 0;
        self.operation_kind = None;
        self.operation_phase = None;
        self.operation_reason.clear();
    }

    /// Leaves the launch on screen behind: a failed one stays in bsm's snapshots until it is cancelled or retried.
    pub fn dismiss_launch(&mut self) {
        if let Some(launch) = &self.progress {
            self.dismissed_launch = Some(launch.key());
        }
    }

    /// The connection went away: drops the conversation and the operation, and keeps the last appearance on screen so the
    /// greeter does not flash.
    pub fn disconnected(&mut self) {
        self.connected = false;
        self.synced = false;
        self.revision = None;
        self.progress = None;
        self.dismissed_launch = None;
        self.clear_operation();
        self.reset_conversation();
    }

    /// The cache images may come from.
    pub fn cache(&self) -> &Path {
        &self.cache
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn availability_labels_and_choices_follow_the_protocol() {
        let all = [
            ("not_signed_in", "Not signed in", true, false),
            ("starting", "Starting", false, true),
            ("running_locked", "Running, locked", true, true),
            ("running_foreground", "Running", true, true),
            ("unavailable", "Unavailable", false, false),
            ("something_new", "Unavailable", false, false),
        ];
        for (value, label, selectable, has_session) in all {
            let state = Availability::parse(value);
            assert_eq!(state.label(), label, "{value}");
            assert_eq!(state.selectable(), selectable, "{value}");
            assert_eq!(state.has_session(), has_session, "{value}");
        }
    }

    #[test]
    fn an_appearance_keeps_only_what_has_the_expected_shape() {
        let good = json!({"color_scheme": "light", "accent": "#E66100", "clock_format": "12h", "reduce_motion": true});
        let appearance = Appearance::normalise(Some(&good));
        assert!(appearance.light);
        assert_eq!(appearance.accent, Some([0xe6, 0x61, 0x00]));
        assert_eq!(appearance.clock, ClockFormat::Twelve);
        assert!(appearance.reduce_motion);

        let bad = json!({"color_scheme": "purple", "accent": "red", "clock_format": 12, "reduce_motion": "yes"});
        assert_eq!(Appearance::normalise(Some(&bad)), Appearance::default());
        assert_eq!(Appearance::normalise(None), Appearance::default());
        assert_eq!(
            Appearance::normalise(Some(&json!({"accent": "#12345"}))).accent,
            None
        );
        assert_eq!(
            Appearance::normalise(Some(&json!({"accent": "#12345g"}))).accent,
            None
        );
    }

    #[test]
    fn an_image_must_lie_under_the_cache_with_no_tricks() {
        let cache = Path::new("/var/lib/bingux/greeter");
        let ok = |path: &str| image_path(cache, Some(path)).is_some();
        assert!(ok("/var/lib/bingux/greeter/1000/avatar.png"));
        assert!(!ok("/var/lib/bingux/greeter"));
        assert!(!ok("/var/lib/bingux/greeter-evil/1000/avatar.png"));
        assert!(!ok("/etc/passwd"));
        assert!(!ok("/var/lib/bingux/greeter/../../../etc/passwd"));
        assert!(!ok("/var/lib/bingux/greeter/1000/.."));
        assert!(!ok("/var/lib/bingux/greeter/1000/a?x=1"));
        assert!(!ok("/var/lib/bingux/greeter/1000/a#b"));
        assert!(!ok("/var/lib/bingux/greeter/1000/a\0b"));
        assert!(!ok("relative/avatar.png"));
        assert!(image_path(cache, None).is_none());
        // A cache named with a trailing slash is the same cache.
        assert!(
            image_path(
                Path::new("/var/lib/bingux/greeter/"),
                Some("/var/lib/bingux/greeter/a.png")
            )
            .is_some()
        );
    }

    #[test]
    fn a_user_needs_a_uid_and_a_name_and_opts_out_of_pictures_on_request() {
        let model = Model::new(PathBuf::from("/cache"));
        assert!(model.normalise_user(&json!({"uid": 1000})).is_none());
        assert!(model.normalise_user(&json!({"user_name": "a"})).is_none());
        assert!(model.normalise_user(&json!("alex")).is_none());
        let user = model
            .normalise_user(&json!({
                "uid": 1000, "user_name": "alex", "display_name": "", "avatar_path": "/cache/1000/avatar.png",
                "wallpaper_path": "/cache/1000/wallpaper.png", "wallpaper_rev": 3, "show_personal_images": true,
                "availability": "running_locked"
            }))
            .expect("a record with a uid and a name");
        assert_eq!(
            user.display_name, "alex",
            "an empty display name falls back to the user name"
        );
        assert!(user.avatar.is_some() && user.wallpaper.is_some());
        assert_eq!(user.wallpaper_rev, 3);
        assert_eq!(user.availability, Availability::RunningLocked);
        let private = model
            .normalise_user(&json!({
                "uid": 1000, "user_name": "alex", "avatar_path": "/cache/1000/avatar.png", "show_personal_images": false
            }))
            .expect("a record");
        assert!(private.avatar.is_none() && private.wallpaper.is_none());
        assert_eq!(private.availability, Availability::Unavailable);
    }

    #[test]
    fn reasons_and_errors_are_in_words() {
        assert_eq!(reason_text("unauthorised"), "not allowed");
        assert_eq!(reason_text("inhibited"), "an application is blocking it");
        assert_eq!(reason_text("shutdown_rejected"), "the system refused");
        assert_eq!(
            reason_text("something_odd_happened"),
            "something odd happened"
        );
        assert_eq!(
            auth_error_text(Some(ErrorCode::PamFailure), "Authentication failure"),
            "Authentication failure"
        );
        assert_eq!(
            auth_error_text(Some(ErrorCode::Timeout), ""),
            "Authentication timed out"
        );
        assert_eq!(
            auth_error_text(Some(ErrorCode::Busy), ""),
            "bsm is busy, try again"
        );
        assert_eq!(auth_error_text(None, ""), "Authentication failed");
    }
}
