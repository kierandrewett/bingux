//! What the greeter's screen knows and does (`GreeterScreen.qml`): the account that is chosen, the session that is chosen, the page of
//! the card, the text of the fields, and how they work with the conversation ([`Auth`]) and the lists ([`Catalog`]). The tree draws
//! it and sends what a person does as [`Msg`]s; it holds none of it.

use std::path::PathBuf;

use bingux_ui::desktop::KioskChrome;
use zeroize::Zeroize;

use crate::auth::{Auth, Effect};
use crate::catalog::{Catalog, Session, User, twin_of};
use crate::commands::Done;
use crate::link;

/// The pages of the card (`KioskPageStack`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    /// The account, its prompt and the session link.
    Login,
    /// Switch user: the accounts and "Other…".
    Accounts,
    /// The session list.
    Sessions,
}

impl Page {
    /// The key the page stack tells pages by (`pageId`).
    pub fn id(self) -> &'static str {
        match self {
            Page::Login => "login",
            Page::Accounts => "accounts",
            Page::Sessions => "sessions",
        }
    }
}

/// The pages and the way back (`KioskPageStack.qml:11-34`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pages {
    pub current: Page,
    history: Vec<Page>,
    /// The last move went forward (a page slides in from the right).
    pub forward: bool,
}

impl Pages {
    fn new() -> Self {
        Self {
            current: Page::Login,
            history: Vec::new(),
            forward: true,
        }
    }

    fn go(&mut self, page: Page) {
        if page == self.current {
            return;
        }
        self.forward = true;
        self.history.push(self.current);
        self.current = page;
    }

    /// Goes back to the page that opened this one; false when there is none.
    fn back(&mut self) -> bool {
        let Some(previous) = self.history.pop() else {
            return false;
        };
        self.forward = false;
        self.current = previous;
        true
    }

    pub fn can_go_back(&self) -> bool {
        !self.history.is_empty()
    }
}

/// What a person did, and what came back from outside.
#[derive(Clone, PartialEq, Eq)]
pub enum Msg {
    /// The password field's text changed. It is a secret: never printed.
    Response(String),
    /// The username field's text changed.
    Username(String),
    /// Return in the password field.
    Submit,
    /// Return in the username field.
    SubmitUsername,
    /// The card's main button, or Return on the card.
    Primary,
    /// "Switch user".
    Secondary,
    Back,
    ChooseUser(String),
    ChooseOther,
    OpenSessions,
    ChooseSession(usize),
    /// "Try again".
    Retry,
    /// greetd said something, or the socket was lost.
    Link(link::Event),
    /// A program finished.
    Done(Done),
    /// The compositor refused to end the greeter's session after greetd took the person's.
    HandoverFailed,
}

/// The picture behind the card and whether it is the blurred copy already.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wallpaper {
    pub path: PathBuf,
    pub pre_blurred: bool,
}

#[derive(Clone)]
pub struct Greeter {
    pub catalog: Catalog,
    pub auth: Auth,
    pub pages: Pages,
    pub selected_user: String,
    pub custom_user: bool,
    pub session_index: usize,
    /// What is typed in the password field.
    pub response: String,
    /// What is typed in the username field of "Other…".
    pub username: String,
    /// Each new count takes the keyboard to the password field.
    pub focus_prompt: u32,
    /// Each new count takes the keyboard to the username field.
    pub focus_username: u32,
    /// Each new count is a change of the password field's text that the greeter made (the answer taken at Return, the field emptied
    /// for a new question), as opposed to the typing's own: the field shows `response` again whatever the typing left in it.
    pub response_reset: u32,
    /// The same for the username field.
    pub username_reset: u32,
}

impl Drop for Greeter {
    /// Every copy of the greeter (one is made for each view) wipes the typed text when it goes.
    fn drop(&mut self) {
        self.response.zeroize();
    }
}

impl Greeter {
    /// A greeter for a connection to greetd that is `available` when a socket was asked for.
    pub fn new(available: bool) -> Self {
        Self {
            catalog: Catalog::new(),
            auth: Auth::new(available),
            pages: Pages::new(),
            selected_user: String::new(),
            custom_user: false,
            session_index: 0,
            response: String::new(),
            username: String::new(),
            focus_prompt: 0,
            focus_username: 0,
            response_reset: 0,
            username_reset: 0,
        }
    }

    // ---- What the screen reads -------------------------------------------------------------------------------------------

    /// The session that is chosen (`selectedSession`): the one at the index, or the last when the list is shorter.
    pub fn selected_session(&self) -> Option<&Session> {
        let sessions = &self.catalog.sessions;
        sessions.get(self.session_index.min(sessions.len().saturating_sub(1)))
    }

    pub fn selected_account(&self) -> Option<&User> {
        self.catalog.user(&self.selected_user)
    }

    pub fn multiple_accounts(&self) -> bool {
        self.catalog.users.len() > 1 || (!self.catalog.users.is_empty() && self.custom_user)
    }

    /// The lists are read and an account and a session are chosen.
    pub fn ready(&self) -> bool {
        self.catalog.loaded() && !self.selected_user.is_empty() && self.selected_session().is_some()
    }

    /// A question is open and the credentials are not taken yet.
    pub fn prompt_open(&self) -> bool {
        self.auth.response_required && !self.auth.finishing()
    }

    /// Whether the password field draws dots: always, except while a question whose answer is meant to be seen is open.
    pub fn password_masked(&self) -> bool {
        !self.auth.response_visible
    }

    pub fn can_submit(&self) -> bool {
        self.ready() && self.prompt_open()
    }

    /// The name over the avatar: nothing for "Other…", where the username field stands.
    pub fn account_display_name(&self) -> String {
        if self.custom_user {
            String::new()
        } else if let Some(account) = self.selected_account() {
            account.shown().to_owned()
        } else {
            self.selected_user.clone()
        }
    }

    pub fn account_picture(&self) -> Option<PathBuf> {
        if self.custom_user {
            return None;
        }
        self.selected_account().and_then(User::picture)
    }

    /// The wallpaper behind the card: the chosen account's, else the remembered account's, so that "Other…" does not cut to the
    /// plain tint while a name is typed (`wallpaperAccount`).
    pub fn wallpaper(&self) -> Option<Wallpaper> {
        let account = self
            .selected_account()
            .filter(|account| !account.wallpaper.is_empty())
            .or_else(|| {
                self.catalog
                    .user(&self.catalog.remembered_user)
                    .filter(|account| !account.wallpaper.is_empty())
            })?;
        let sharp = PathBuf::from(&account.wallpaper);
        match twin_of(&sharp).filter(|_| account.twin) {
            Some(twin) => Some(Wallpaper {
                path: twin,
                pre_blurred: true,
            }),
            None => Some(Wallpaper {
                path: sharp,
                pre_blurred: false,
            }),
        }
    }

    /// What the password field asks: greetd's prompt while one is open, else "Password".
    pub fn prompt_text(&self) -> &str {
        if self.prompt_open() && !self.auth.prompt.is_empty() {
            &self.auth.prompt
        } else {
            "Password"
        }
    }

    /// The card's title and buttons (`GreeterScreen.qml:37-46`).
    pub fn chrome(&self) -> KioskChrome {
        let login = self.pages.current == Page::Login;
        KioskChrome {
            title: match self.pages.current {
                Page::Accounts => "Choose an account".to_owned(),
                Page::Sessions => "Session".to_owned(),
                Page::Login if self.custom_user => "Sign in".to_owned(),
                Page::Login => self.account_display_name(),
            },
            back: self.pages.can_go_back(),
            primary: "Log in".to_owned(),
            primary_enabled: self.can_submit() && !self.response.is_empty(),
            primary_visible: login,
            secondary: "Switch user".to_owned(),
            secondary_icon: Some("avatar-default-symbolic".to_owned()),
            secondary_visible: login && self.multiple_accounts(),
            ..KioskChrome::default()
        }
    }

    /// Whether the card's footer has a button to show: the account and session pages have none, and the card is shorter for it.
    pub fn footer_shown(&self) -> bool {
        let chrome = self.chrome();
        chrome.primary_visible || chrome.secondary_visible
    }

    // ---- What a person does ----------------------------------------------------------------------------------------------

    /// Takes `msg`, and answers what the caller must do for it.
    pub fn update(&mut self, msg: Msg) -> Vec<Effect> {
        let ready_before = self.ready();
        let prompts_before = self.auth.prompts;
        let mut effects = Vec::new();
        match msg {
            Msg::Response(text) => {
                self.response.zeroize();
                self.response = text;
            }
            Msg::Username(text) => self.username = text,
            Msg::Submit | Msg::Primary => self.submit_response(&mut effects),
            Msg::SubmitUsername => {
                let name = self.username.trim().to_owned();
                if !name.is_empty() {
                    self.select_user(&name, &mut effects);
                }
            }
            Msg::Secondary => self.pages.go(Page::Accounts),
            Msg::Back => {
                if self.pages.back() {
                    self.focus_prompt();
                }
            }
            Msg::ChooseUser(name) => {
                self.select_user(&name, &mut effects);
                self.pages.back();
            }
            Msg::ChooseOther => self.open_custom_user(&mut effects),
            Msg::OpenSessions => self.pages.go(Page::Sessions),
            Msg::ChooseSession(index) => {
                self.session_index = index;
                self.pages.back();
                self.focus_prompt();
            }
            Msg::Retry => effects.extend(self.auth.start()),
            Msg::Link(link::Event::Reply(reply)) => effects.extend(self.auth.on_reply(reply)),
            Msg::Link(link::Event::Lost(reason)) => {
                self.auth.lost();
                effects.push(Effect::Warn(format!(
                    "the connection to greetd is lost: {reason}"
                )));
            }
            Msg::HandoverFailed => self.auth.handover_failed(),
            Msg::Done(done) => self.done(done, &mut effects),
        }
        self.auth.session = self.selected_session().cloned();
        if !ready_before && self.ready() && !self.auth.active() && !self.auth.finishing() {
            effects.extend(self.auth.start());
        }
        if self.auth.prompts != prompts_before {
            // A question was put: the field is empty and has the keyboard (`onResponseRequested`).
            self.response.zeroize();
            self.response_reset += 1;
            self.focus_prompt();
        }
        effects
    }

    fn done(&mut self, done: Done, effects: &mut Vec<Effect>) {
        let last = match done {
            Done::Users(users) => {
                self.catalog.users = users;
                self.catalog.arrived()
            }
            Done::Failed(text) => {
                effects.push(Effect::Warn(text));
                false
            }
            Done::Sessions(sessions) => {
                if sessions.is_empty() {
                    effects.push(Effect::Warn("no session is installed to start".to_owned()));
                    self.auth.fail("No session is installed.");
                }
                self.catalog.sessions = sessions;
                self.catalog.arrived()
            }
            Done::Recalled { user, session } => {
                self.catalog.remembered_user = user;
                self.catalog.remembered_session = session;
                self.catalog.arrived()
            }
            Done::Biometrics {
                user,
                fingerprint,
                face,
            } => {
                self.auth.biometrics(&user, fingerprint, face);
                false
            }
            Done::Remembered => {
                effects.extend(self.auth.remembered());
                false
            }
            Done::Exited => {
                effects.extend(self.auth.finish());
                false
            }
        };
        if last {
            self.choose_initial_user(effects);
        }
    }

    fn submit_response(&mut self, effects: &mut Vec<Effect>) {
        if !self.can_submit() {
            return;
        }
        let text = std::mem::take(&mut self.response);
        self.response_reset += 1;
        effects.extend(self.auth.respond(text));
    }

    /// Takes the keyboard to the field of the page: only the login page has one.
    fn focus_prompt(&mut self) {
        if self.pages.current != Page::Login {
            return;
        }
        if self.custom_user {
            self.focus_username += 1;
        } else {
            self.focus_prompt += 1;
        }
    }

    fn select_user(&mut self, name: &str, effects: &mut Vec<Effect>) {
        if name == self.selected_user && !self.custom_user {
            return;
        }
        if self.auth.active() || self.auth.finishing() {
            effects.extend(self.auth.cancel());
        }
        self.custom_user = false;
        self.selected_user = name.to_owned();
        self.auth.set_user(name);
        effects.extend(self.auth.start());
        self.focus_prompt();
    }

    /// The remembered account when it still exists, else the first, else "Other…"; the remembered session when it is in the list.
    fn choose_initial_user(&mut self, effects: &mut Vec<Effect>) {
        let remembered = self.catalog.remembered_user.clone();
        if !remembered.is_empty() && self.catalog.user(&remembered).is_some() {
            self.select_user(&remembered, effects);
        } else if let Some(first) = self.catalog.users.first().map(|user| user.name.clone()) {
            self.select_user(&first, effects);
        } else {
            self.custom_user = true;
        }
        self.session_index = self
            .catalog
            .sessions
            .iter()
            .position(|session| session.id == self.catalog.remembered_session)
            .unwrap_or(0);
    }

    fn open_custom_user(&mut self, effects: &mut Vec<Effect>) {
        if self.auth.active() || self.auth.finishing() {
            effects.extend(self.auth.cancel());
        }
        self.custom_user = true;
        self.selected_user.clear();
        self.username.clear();
        self.username_reset += 1;
        self.pages.back();
        self.focus_username += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::greetd::{MessageKind, Reply, Request};

    fn user(name: &str, shown: &str) -> User {
        User {
            name: name.to_owned(),
            display_name: shown.to_owned(),
            ..User::default()
        }
    }

    fn session(id: &str, name: &str) -> Session {
        Session {
            id: id.to_owned(),
            name: name.to_owned(),
            command: vec![format!("{id}-session")],
            desktop_names: name.to_owned(),
        }
    }

    /// A greeter whose three reads came back: two accounts, two sessions, and `ada` and `gnoblin` remembered.
    fn loaded(remembered_user: &str, remembered_session: &str) -> (Greeter, Vec<Effect>) {
        let mut greeter = Greeter::new(true);
        let mut effects = Vec::new();
        effects.extend(greeter.update(Msg::Done(Done::Users(vec![
            user("luna", "Luna Lovegood"),
            user("ada", "Ada Lovelace"),
        ]))));
        effects.extend(greeter.update(Msg::Done(Done::Sessions(vec![
            session("gnoblin", "Gnoblin"),
            session("sway", "Sway"),
        ]))));
        effects.extend(greeter.update(Msg::Done(Done::Recalled {
            user: remembered_user.to_owned(),
            session: remembered_session.to_owned(),
        })));
        (greeter, effects)
    }

    fn created(effects: &[Effect]) -> Vec<String> {
        effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Send(Request::CreateSession { username }) => Some(username.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_remembered_account_and_session_are_chosen_and_its_conversation_starts() {
        let (greeter, effects) = loaded("ada", "sway");
        assert_eq!(greeter.selected_user, "ada");
        assert_eq!(greeter.session_index, 1);
        assert_eq!(
            greeter.selected_session().map(|s| s.id.as_str()),
            Some("sway")
        );
        assert_eq!(
            created(&effects),
            ["ada"],
            "one conversation, for the remembered account"
        );
        assert!(greeter.ready());
    }

    #[test]
    fn with_nothing_remembered_the_first_account_and_session_are_chosen() {
        let (greeter, effects) = loaded("", "");
        assert_eq!(greeter.selected_user, "luna");
        assert_eq!(greeter.session_index, 0);
        assert_eq!(created(&effects), ["luna"]);
    }

    #[test]
    fn a_remembered_account_that_is_gone_is_not_chosen() {
        let (greeter, _) = loaded("mallory", "plasma");
        assert_eq!(greeter.selected_user, "luna");
        assert_eq!(greeter.session_index, 0);
    }

    #[test]
    fn with_no_accounts_the_other_user_form_is_what_there_is() {
        let mut greeter = Greeter::new(true);
        greeter.update(Msg::Done(Done::Users(Vec::new())));
        greeter.update(Msg::Done(Done::Sessions(vec![session(
            "gnoblin", "Gnoblin",
        )])));
        greeter.update(Msg::Done(Done::Recalled {
            user: String::new(),
            session: String::new(),
        }));
        assert!(greeter.custom_user);
        assert!(!greeter.ready());
        assert_eq!(greeter.chrome().title, "Sign in");
        assert!(!greeter.chrome().secondary_visible, "nobody to switch to");
        let effects = greeter.update(Msg::Username("  ada ".to_owned()));
        assert!(effects.is_empty());
        let effects = greeter.update(Msg::SubmitUsername);
        assert_eq!(created(&effects), ["ada"], "the name is trimmed");
        assert!(!greeter.custom_user);
        assert_eq!(
            greeter.chrome().title,
            "ada",
            "no display name: the account's"
        );
    }

    #[test]
    fn the_card_names_the_account_and_offers_a_switch_when_there_are_several() {
        let (greeter, _) = loaded("ada", "gnoblin");
        let chrome = greeter.chrome();
        assert_eq!(chrome.title, "Ada Lovelace");
        assert!(chrome.secondary_visible && chrome.primary_visible);
        assert_eq!(chrome.secondary, "Switch user");
        assert_eq!(chrome.primary, "Log in");
        assert!(!chrome.back);
        assert!(!chrome.primary_enabled, "no question is open yet");
    }

    #[test]
    fn a_question_opens_the_field_and_the_typed_answer_enables_log_in() {
        let (mut greeter, _) = loaded("ada", "gnoblin");
        greeter.update(Msg::Link(link::Event::Reply(Reply::AuthMessage {
            kind: MessageKind::Secret,
            text: "Password: ".to_owned(),
        })));
        assert!(greeter.can_submit());
        assert_eq!(greeter.prompt_text(), "Password");
        assert!(greeter.focus_prompt >= 1, "the field takes the keyboard");
        assert!(!greeter.chrome().primary_enabled);
        greeter.update(Msg::Response("hunter2".to_owned()));
        assert!(greeter.chrome().primary_enabled);
        let effects = greeter.update(Msg::Submit);
        assert_eq!(
            effects,
            [Effect::Send(Request::PostAuthMessageResponse {
                response: Some("hunter2".to_owned())
            })]
        );
        assert!(
            greeter.response.is_empty(),
            "the field is cleared as it is sent"
        );
        assert_eq!(
            greeter.response_reset, 2,
            "and the field is told: once for the question that emptied it, once for the answer taken"
        );
    }

    #[test]
    fn return_with_nothing_asked_for_sends_nothing() {
        let (mut greeter, _) = loaded("ada", "gnoblin");
        greeter.update(Msg::Response("x".to_owned()));
        assert!(greeter.update(Msg::Primary).is_empty());
        assert_eq!(greeter.response, "x");
    }

    #[test]
    fn switching_user_cancels_the_open_conversation_and_starts_the_other() {
        let (mut greeter, _) = loaded("ada", "gnoblin");
        greeter.update(Msg::Secondary);
        assert_eq!(greeter.pages.current, Page::Accounts);
        assert_eq!(greeter.chrome().title, "Choose an account");
        assert!(greeter.chrome().back && !greeter.chrome().primary_visible);
        let effects = greeter.update(Msg::ChooseUser("luna".to_owned()));
        assert_eq!(
            effects
                .iter()
                .filter_map(|effect| match effect {
                    Effect::Send(request) => Some(request.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            [
                Request::CancelSession,
                Request::CreateSession {
                    username: "luna".to_owned()
                }
            ]
        );
        assert_eq!(greeter.pages.current, Page::Login);
        assert_eq!(greeter.selected_user, "luna");
    }

    #[test]
    fn choosing_the_account_that_is_chosen_changes_nothing_but_the_page() {
        let (mut greeter, _) = loaded("ada", "gnoblin");
        greeter.update(Msg::Secondary);
        let effects = greeter.update(Msg::ChooseUser("ada".to_owned()));
        assert!(effects.is_empty());
        assert_eq!(greeter.pages.current, Page::Login);
    }

    #[test]
    fn other_opens_the_username_form_and_cancels_what_was_open() {
        let (mut greeter, _) = loaded("ada", "gnoblin");
        greeter.update(Msg::Secondary);
        let effects = greeter.update(Msg::ChooseOther);
        assert_eq!(effects, [Effect::Send(Request::CancelSession)]);
        assert!(greeter.custom_user && greeter.selected_user.is_empty());
        assert_eq!(greeter.pages.current, Page::Login);
        assert!(greeter.focus_username >= 1);
        assert!(!greeter.ready());
        assert!(
            greeter.chrome().secondary_visible,
            "back to the list is a switch away"
        );
    }

    #[test]
    fn the_session_page_chooses_the_session_and_goes_back() {
        let (mut greeter, _) = loaded("ada", "gnoblin");
        greeter.update(Msg::OpenSessions);
        assert_eq!(greeter.chrome().title, "Session");
        greeter.update(Msg::ChooseSession(1));
        assert_eq!(greeter.session_index, 1);
        assert_eq!(greeter.pages.current, Page::Login);
        assert_eq!(
            greeter.auth.session.as_ref().map(|s| s.id.as_str()),
            Some("sway")
        );
    }

    #[test]
    fn back_returns_to_the_page_that_opened_this_one_and_not_past_the_first() {
        let (mut greeter, _) = loaded("ada", "gnoblin");
        greeter.update(Msg::Secondary);
        greeter.update(Msg::Back);
        assert_eq!(greeter.pages.current, Page::Login);
        assert!(!greeter.pages.forward);
        let before = greeter.focus_prompt;
        greeter.update(Msg::Back);
        assert_eq!(greeter.pages.current, Page::Login);
        assert_eq!(greeter.focus_prompt, before, "nothing to go back to");
    }

    #[test]
    fn a_session_index_past_the_list_reads_the_last_session() {
        let (mut greeter, _) = loaded("ada", "gnoblin");
        greeter.session_index = 9;
        assert_eq!(
            greeter.selected_session().map(|s| s.id.as_str()),
            Some("sway")
        );
    }

    #[test]
    fn the_wallpaper_is_the_chosen_accounts_else_the_remembered_ones_and_prefers_the_blurred_copy()
    {
        let mut greeter = Greeter::new(true);
        let mut luna = user("luna", "Luna");
        luna.wallpaper = "/snap/luna/wallpaper".to_owned();
        luna.twin = true;
        let mut ada = user("ada", "Ada");
        ada.wallpaper = "/snap/ada/wallpaper".to_owned();
        greeter.catalog.users = vec![luna, ada, user("rex", "Rex")];
        greeter.catalog.remembered_user = "luna".to_owned();
        greeter.selected_user = "ada".to_owned();
        assert_eq!(
            greeter.wallpaper(),
            Some(Wallpaper {
                path: PathBuf::from("/snap/ada/wallpaper"),
                pre_blurred: false
            })
        );
        greeter.selected_user = "rex".to_owned();
        assert_eq!(
            greeter.wallpaper(),
            Some(Wallpaper {
                path: PathBuf::from("/snap/luna/wallpaper-blur"),
                pre_blurred: true
            }),
            "an account with no picture shows the remembered one's, blurred copy first"
        );
        greeter.selected_user.clear();
        greeter.custom_user = true;
        assert!(greeter.wallpaper().is_some(), "'Other…' keeps the picture");
        greeter.catalog.remembered_user.clear();
        assert_eq!(greeter.wallpaper(), None);
    }

    #[test]
    fn biometrics_change_the_hint_of_the_chosen_account_only() {
        let (mut greeter, _) = loaded("ada", "gnoblin");
        greeter.update(Msg::Done(Done::Biometrics {
            user: "ada".to_owned(),
            fingerprint: true,
            face: false,
        }));
        assert_eq!(
            greeter.auth.status_text(),
            "Fingerprint or enter your password"
        );
        greeter.update(Msg::Done(Done::Biometrics {
            user: "luna".to_owned(),
            fingerprint: false,
            face: true,
        }));
        assert_eq!(
            greeter.auth.status_text(),
            "Fingerprint or enter your password"
        );
    }

    #[test]
    fn a_lost_connection_is_the_status_and_nothing_can_be_submitted() {
        let (mut greeter, _) = loaded("ada", "gnoblin");
        greeter.update(Msg::Link(link::Event::Lost("gone".to_owned())));
        assert!(greeter.auth.status_is_error);
        assert!(!greeter.can_submit());
    }

    #[test]
    fn the_reason_a_connection_was_lost_goes_to_the_journal() {
        let (mut greeter, _) = loaded("ada", "gnoblin");
        let effects = greeter.update(Msg::Link(link::Event::Lost(
            "greetd closed the connection".to_owned(),
        )));
        assert!(effects.iter().any(
            |effect| matches!(effect, Effect::Warn(text) if text.contains("greetd closed the connection"))
        ));
    }

    #[test]
    fn a_refused_handover_leaves_the_spinner_and_says_so() {
        let (mut greeter, _) = loaded("ada", "gnoblin");
        greeter.update(Msg::Link(link::Event::Reply(Reply::AuthMessage {
            kind: MessageKind::Secret,
            text: "Password: ".to_owned(),
        })));
        greeter.update(Msg::Response("right".to_owned()));
        greeter.update(Msg::Submit);
        greeter.update(Msg::Link(link::Event::Reply(Reply::Success)));
        assert!(greeter.auth.finishing());
        greeter.update(Msg::HandoverFailed);
        assert!(!greeter.auth.finishing());
        assert!(greeter.auth.status_is_error);
        assert_eq!(
            greeter.auth.status,
            "Could not start the session. Try again."
        );
    }
}
