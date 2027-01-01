//! The lock screen program: the account, the clock and the PAM conversations wired to the screen.
//!
//! [`Lock`] is the [`LockApp`] of the client path in `bingux_ui::session_lock`. It owns the typed secret (one buffer, wiped
//! when it is sent, when the keyboard leaves, when a prompt arrives and when the program ends) and feeds the screen only what
//! may be shown: the status, the prompt, and the number of dots. The conversations run in `bingux-pam` threads and report
//! through a [`Poster`]; every state change goes through [`Auth`] (`model.rs`) so the behaviour is decided in one place.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use bingux_pam::{Conversation, Event as PamEvent, Kind, Outcome as PamOutcome, Secret, Service};
use bingux_statusd_client::feed::Message as FeedMessage;
use bingux_statusd_client::input::Layouts;
use bingux_statusd_client::metrics::Metrics;
use bingux_statusd_client::monitor::Monitor;
use bingux_statusd_client::readout::{self, Readout, Scale};
use bingux_ui::desktop::{
    BarView, CardView, ClockFace, FieldText, FieldView, MetricReadout, MetricScale, OsdReading,
    ScreenView, desktop_scope, flat_desktop_scope, session_bar, session_osd, session_screen,
};
use bingux_ui::embed::view::{Element, IntoElement};
use bingux_ui::embed::{KeyEvent, Shared};
use bingux_ui::format::Moment;
use bingux_ui::session_lock::{Control, LockApp, Output, Poster};

use crate::account::{self, Account};
use crate::clock;
use crate::indicators;
use crate::layouts;
use crate::model::{Auth, Effect, Event, HINT_PASSWORD, Message, Outcome};
use crate::osd::{self, Record, Requests};
use crate::statusd;

/// The PAM service of the password conversation (`data/pam/bingux-lock`).
const PASSWORD_SERVICE: &str = "bingux-lock";
/// The PAM service of the fingerprint conversation (`data/pam/bingux-lock-fingerprint`).
const FINGERPRINT_SERVICE: &str = "bingux-lock-fingerprint";
/// How long the exit plays before the session is handed back: `Theme.sessionExitMotion`.
const EXIT_MS: u64 = 360;

/// What the program is told.
pub enum Msg {
    /// The password conversation reported. The number says which conversation, so a report of one that was replaced is dropped.
    Password(u64, PamEvent),
    /// The fingerprint conversation reported.
    Fingerprint(u64, PamEvent),
    /// The account was read.
    Account(Account),
    /// The wallpaper was read.
    Wallpaper(Option<PathBuf>),
    /// What the account can sign in with besides a password was read: `(fingerprint, face)`.
    Biometrics(bool, bool),
    /// The minute changed.
    Minute,
    /// The exit motion ended.
    ExitPlayed,
    /// The icons of the controls cluster were read.
    Indicators(Vec<String>),
    /// The status daemon's feed said something: a record with the readings of the monitor pill, or that it went quiet.
    Statusd(FeedMessage),
    /// The graphs of the monitor pill move their end (every 2 s).
    Tick,
    /// The layouts the seat tells and the one in use, read through the top-bar plugin; none when it could not be asked or the seat
    /// tells none.
    Layouts(Option<Layouts>),
    /// A row of the layout menu was chosen.
    LayoutChosen(usize),
    /// The change of layout ended: the layouts once the seat showed the choice, or none when it did not.
    LayoutChanged(Option<Layouts>),
    /// The layout menu of an output opened (`true`) or went.
    LayoutMenu(String, bool),
    /// The volume card's daemon sent a request.
    Osd(Record),
    /// A request of the card may have run out.
    OsdExpire,
    /// The arrow of the field was pressed.
    Submit,
    /// "Try again" was pressed.
    Retry,
}

/// What every output's root reads.
#[derive(Clone, PartialEq)]
struct Look {
    screen: ScreenView,
    /// The output whose field has the keyboard.
    focus: Option<String>,
    /// The cards that show: the connectors each is for, and what it says.
    cards: Vec<(Vec<String>, OsdReading)>,
    bar: BarView,
}

/// How the program is set up.
pub struct Settings {
    /// Draw with the flat palette and no motion: software rendering (`BINGUX_SOFTWARE_RENDERING=1`).
    pub flat: bool,
    /// Read the PAM services from this directory instead of the system's (a test build only).
    pub pam_dir: Option<PathBuf>,
}

/// The lock screen.
pub struct Lock {
    settings: Settings,
    auth: Auth,
    secret: Secret,
    login: String,
    account: Account,
    wallpaper: Option<PathBuf>,
    twelve_hour: bool,
    shakes: u32,
    look: Shared<Look>,
    password: Option<Conversation>,
    fingerprint: Option<Conversation>,
    /// Which conversation of each kind is the current one, so a late report of a replaced one is recognised.
    password_generation: u64,
    fingerprint_generation: u64,
    focus: Option<String>,
    requests: Requests,
    indicators: Vec<String>,
    /// What the monitor pill shows, and the sample the history last took (`Desk::drain` in the shell's plugins).
    metrics: Metrics,
    last_sampled: Option<i64>,
    monitors: Vec<Monitor>,
    layouts: Option<Layouts>,
    /// The thread that reads the layouts from the top-bar plugin and asks it to switch one; started with the program.
    layout_worker: Option<layouts::Worker>,
    layout_busy: bool,
    layout_error: Option<String>,
    /// The layout a cycle asked for while another change ran, and the one the cycle has reached while Super is held.
    layout_next: Option<usize>,
    layout_cycle: Option<usize>,
    /// The output whose layout menu is up: the keys belong to it then.
    layout_menu: Option<String>,
}

impl Lock {
    /// A lock for the user in `$USER`.
    pub fn new(settings: Settings) -> Self {
        let login = account::login_name();
        let twelve_hour = clock::twelve_hour();
        let account = Account {
            display_name: login.clone(),
            picture: None,
        };
        let lock = Self {
            auth: Auth::new(),
            secret: Secret::new(),
            account,
            wallpaper: None,
            twelve_hour,
            shakes: 0,
            look: Shared::new(Look {
                screen: ScreenView {
                    card: CardView {
                        name: String::new(),
                        picture: None,
                        status: HINT_PASSWORD.to_owned(),
                        error: false,
                        field: FieldView {
                            prompt: "Password".to_owned(),
                            text: FieldText::Masked(0),
                            enabled: false,
                            focused: false,
                            submit_label: "Unlock".to_owned(),
                            backdrop: None,
                        },
                        retry: false,
                        shakes: 0,
                    },
                    clock: ClockFace {
                        date: String::new(),
                        time: String::new(),
                        period: None,
                    },
                    wallpaper: None,
                    leaving: false,
                },
                focus: None,
                cards: Vec::new(),
                bar: BarView {
                    date: String::new(),
                    time: String::new(),
                    metrics: None,
                    keyboard: None,
                    indicators: Vec::new(),
                },
            }),
            login,
            settings,
            password: None,
            fingerprint: None,
            password_generation: 0,
            fingerprint_generation: 0,
            focus: None,
            requests: Requests::default(),
            indicators: Vec::new(),
            metrics: Metrics::default(),
            last_sampled: None,
            monitors: statusd::monitors(),
            layouts: None,
            layout_worker: None,
            layout_busy: false,
            layout_error: None,
            layout_next: None,
            layout_cycle: None,
            layout_menu: None,
        };
        lock.publish();
        lock
    }

    /// Reads the account, the wallpaper and the biometrics on threads of their own and posts what they find.
    pub fn read_account(&self, poster: &Poster<Msg>) {
        let login = self.login.clone();
        let account_poster = poster.clone();
        std::thread::spawn(move || {
            if let Some(account) = account::read_account(&login) {
                account_poster.post(Msg::Account(account));
            }
        });
        let wallpaper_poster = poster.clone();
        std::thread::spawn(move || {
            wallpaper_poster.post(Msg::Wallpaper(account::read_wallpaper()));
        });
        let login = self.login.clone();
        let biometrics_poster = poster.clone();
        std::thread::spawn(move || {
            let (fingerprint, face) = account::read_biometrics(&login);
            biometrics_poster.post(Msg::Biometrics(fingerprint, face));
        });
    }

    fn motion_ms(&self, ms: u64) -> Duration {
        if self.settings.flat {
            Duration::ZERO
        } else {
            Duration::from_millis(ms)
        }
    }

    /// What the field shows of the secret.
    fn field_text(&self) -> FieldText {
        if self.auth.echo_visible() {
            FieldText::Visible(self.secret.visible().to_owned())
        } else {
            FieldText::Masked(self.secret.dots())
        }
    }

    /// The status daemon's feed said something at `now_ms`. The monitor pill reads it; the keyboard layouts do not come from it,
    /// so a feed that went quiet leaves the selector as the seat last told it.
    fn on_statusd(&mut self, message: FeedMessage, now_ms: i64) {
        self.metrics.apply(message, &mut self.last_sampled, now_ms);
    }

    /// The tick that keeps a quiet feed's graphs sliding.
    fn on_tick(&mut self, now_ms: i64) {
        self.metrics.advance(now_ms);
    }

    /// The bar: the system monitors while the status daemon's feed is fresh, the date and the time of the clock pill (`ddd d MMM`
    /// and `hh:mm`, never 12 hour), the keyboard layouts and the cluster.
    fn bar(&self, now: Moment) -> BarView {
        let face = clock::face(now, false);
        BarView {
            date: face.date,
            time: face.time,
            metrics: self.metrics.available.then(|| {
                self.monitors
                    .iter()
                    .map(|monitor| metric_readout(readout::readout_of(*monitor, &self.metrics)))
                    .collect()
            }),
            keyboard: self.layouts.as_ref().map(|layouts| {
                layouts::view(
                    layouts,
                    self.layout_busy,
                    self.layout_error.clone(),
                    self.layout_cycle,
                )
            }),
            indicators: self.indicators.clone(),
        }
    }

    /// Writes what the screens show from the state.
    fn publish(&self) {
        let now = Moment::now();
        let screen = ScreenView {
            card: CardView {
                name: self.account.display_name.clone(),
                picture: self.account.picture.clone(),
                status: self.auth.status_text().to_owned(),
                error: self.auth.status_is_error(),
                field: FieldView {
                    prompt: self.auth.prompt_text().to_owned(),
                    text: self.field_text(),
                    enabled: self.auth.can_submit(),
                    focused: false,
                    submit_label: "Unlock".to_owned(),
                    backdrop: None,
                },
                retry: self.auth.show_retry(),
                shakes: self.shakes,
            },
            clock: clock::face(now, self.twelve_hour),
            wallpaper: self.wallpaper.clone(),
            leaving: self.auth.leaving(),
        };
        self.look.set(Look {
            screen,
            focus: self.focus.clone(),
            cards: self.requests.cards(),
            bar: self.bar(now),
        });
    }

    /// Carries out what the model asked for.
    fn carry_out(&mut self, effects: Vec<Effect>, control: &mut Control<Msg>) {
        for effect in effects {
            match effect {
                Effect::StartPassword => self.start_password(control),
                Effect::StartFingerprint => self.start_fingerprint(control),
                Effect::AbortPassword => self.password = None,
                Effect::AbortFingerprint => self.fingerprint = None,
                Effect::ClearResponse => self.secret.wipe(),
                Effect::Shake => self.shakes = self.shakes.wrapping_add(1),
                Effect::PlayExit => {
                    self.secret.wipe();
                    control.after(self.motion_ms(EXIT_MS), Msg::ExitPlayed);
                }
                Effect::Unlock => control.unlock(),
                Effect::Quit => control.quit(),
            }
        }
    }

    fn service(&self, name: &str) -> Service {
        let service = Service::new(name, self.login.clone());
        match &self.settings.pam_dir {
            Some(dir) => service.in_dir(dir),
            None => service,
        }
    }

    fn start_password(&mut self, control: &Control<Msg>) {
        self.password_generation += 1;
        let (generation, poster) = (self.password_generation, control.poster());
        self.password = Some(Conversation::start(
            self.service(PASSWORD_SERVICE),
            move |event| {
                poster.post(Msg::Password(generation, event));
            },
        ));
    }

    fn start_fingerprint(&mut self, control: &Control<Msg>) {
        self.fingerprint_generation += 1;
        let (generation, poster) = (self.fingerprint_generation, control.poster());
        self.fingerprint = Some(Conversation::start(
            self.service(FINGERPRINT_SERVICE),
            move |event| {
                poster.post(Msg::Fingerprint(generation, event));
            },
        ));
    }

    fn feed(&mut self, event: Event, control: &mut Control<Msg>) {
        let effects = self.auth.apply(event);
        self.carry_out(effects, control);
    }

    /// Sends what is typed to the conversation that asked for it, and empties the field first (`AuthCard.qml:60-66`).
    fn submit(&mut self) {
        if !self.auth.can_submit() {
            return;
        }
        let response = self.secret.into_bytes();
        self.auth.responded();
        match &self.password {
            Some(conversation) => conversation.respond(response),
            None => drop(response),
        }
    }

    fn handle_password(&mut self, event: PamEvent, control: &mut Control<Msg>) {
        log_pam("password", &event);
        let event = match event {
            PamEvent::Trace(_) => return,
            PamEvent::Message { text, kind } => Event::Message(Message {
                text,
                is_error: kind == Kind::Error,
                response_required: matches!(kind, Kind::PromptHidden | Kind::PromptVisible),
                echo: kind == Kind::PromptVisible,
            }),
            PamEvent::Completed(outcome) => Event::Completed(outcome_of(outcome)),
            PamEvent::Unavailable(_) => Event::ServiceError,
        };
        if !matches!(event, Event::Message(_)) {
            // A finished conversation takes no more responses.
            self.password = None;
        }
        self.feed(event, control);
    }

    fn handle_fingerprint(&mut self, event: PamEvent, control: &mut Control<Msg>) {
        log_pam("fingerprint", &event);
        if matches!(event, PamEvent::Trace(_)) {
            return;
        }
        if !matches!(event, PamEvent::Message { .. }) {
            self.fingerprint = None;
        }
        match event {
            // The reader's messages ("Place your finger") are informational and never replace the password prompt.
            PamEvent::Message { .. } | PamEvent::Trace(_) => {}
            PamEvent::Completed(outcome) => {
                self.feed(Event::FingerprintCompleted(outcome_of(outcome)), control)
            }
            PamEvent::Unavailable(_) => {
                self.feed(Event::FingerprintCompleted(Outcome::Error), control)
            }
        }
    }

    /// Whether `key` is one the field takes, and what it does to the secret. `false` leaves it to the root (Tab moves between
    /// the bar and the link).
    fn edit(&mut self, key: &KeyEvent<'_>) -> bool {
        if !self.auth.can_submit() || self.focus.is_none() {
            return false;
        }
        if key.modifiers.ctrl || key.modifiers.alt || key.modifiers.logo {
            return false;
        }
        match key.keysym {
            "Return" | "KP_Enter" => {
                self.submit();
                true
            }
            "BackSpace" => {
                self.secret.pop();
                true
            }
            _ if key.text.chars().any(|character| !character.is_control()) => {
                self.secret.push_str(key.text);
                true
            }
            _ => false,
        }
    }

    /// Asks for layout `index`, or keeps it for when the change under way is done.
    fn choose_layout(&mut self, index: usize) {
        let source = self
            .layouts
            .as_ref()
            .and_then(|layouts| layouts.sources.get(index))
            .cloned();
        let (Some(source), Some(worker)) = (source, &self.layout_worker) else {
            return;
        };
        if self.layout_busy {
            self.layout_next = Some(index);
            return;
        }
        worker.select(&source);
        self.layout_busy = true;
        self.layout_error = None;
    }

    /// Super+Space (Shift: backwards): the next layout from the one the cycle has reached, or from the one in use.
    fn cycle_layout(&mut self, backward: bool) {
        let Some(layouts) = &self.layouts else { return };
        let count = layouts.sources.len();
        if count == 0 {
            return;
        }
        let from = self.layout_cycle.or(layouts.current).unwrap_or(0);
        let next = (from + if backward { count - 1 } else { 1 }) % count;
        self.layout_cycle = Some(next);
        self.choose_layout(next);
    }
}

/// Writes one line of the program's log for what a PAM conversation reported: the step results, the prompts and messages the
/// stack showed, how it ended. The answers are never in it, and nothing here reads the secret.
fn log_pam(conversation: &str, event: &PamEvent) {
    match event {
        PamEvent::Trace(step) => eprintln!("bingux-lock: pam {conversation}: {step}"),
        PamEvent::Message { text, kind } => {
            eprintln!("bingux-lock: pam {conversation}: {kind:?}: {text}");
        }
        PamEvent::Completed(outcome) => {
            eprintln!("bingux-lock: pam {conversation}: ended {outcome:?}");
        }
        PamEvent::Unavailable(what) => {
            eprintln!("bingux-lock: pam {conversation}: could not run: {what}");
        }
    }
}

/// What the bar draws of one monitor's reading.
fn metric_readout(readout: Readout) -> MetricReadout {
    MetricReadout {
        caption: readout.caption.to_owned(),
        value: readout.value,
        reserved: readout.reserved.to_owned(),
        number: readout.number,
        points: Rc::new(readout.points),
        end: readout.end,
        graph: readout.graph,
        scale: match readout.scale {
            Scale::Fixed(top) => MetricScale::Fixed(top),
            Scale::AtLeast(floor) => MetricScale::AtLeast(floor),
            Scale::Rate => MetricScale::Rate,
        },
        accent: readout.accent,
    }
}

fn outcome_of(outcome: PamOutcome) -> Outcome {
    match outcome {
        PamOutcome::Success => Outcome::Success,
        PamOutcome::Failed => Outcome::Failed,
        PamOutcome::MaxTries => Outcome::MaxTries,
    }
}

impl LockApp for Lock {
    type Message = Msg;

    fn root(&mut self, output: &Output, poster: &Poster<Msg>) -> Box<dyn Fn() -> Element> {
        eprintln!(
            "bingux-lock: output {}: surface {}x{} at scale {}",
            output.name, output.size.0, output.size.1, output.scale
        );
        let look = self.look.clone();
        let name = output.name.clone();
        let flat = self.settings.flat;
        let submit = poster.clone();
        let retry = poster.clone();
        let submit: Rc<dyn Fn()> = Rc::new(move || {
            submit.post(Msg::Submit);
        });
        let retry: Rc<dyn Fn()> = Rc::new(move || {
            retry.post(Msg::Retry);
        });
        let chosen = poster.clone();
        let menu = poster.clone();
        Box::new(move || {
            let mut look = look.use_value();
            look.screen.card.field.focused = look.focus.as_deref() == Some(name.as_str());
            let (on_submit, on_retry) = (Rc::clone(&submit), Rc::clone(&retry));
            let card = look
                .cards
                .iter()
                .find(|(outputs, _)| outputs.contains(&name))
                .map(|(_, reading)| reading.clone());
            let (chosen, menu, output) = (chosen.clone(), menu.clone(), name.clone());
            let bar = session_bar(look.bar)
                .on_layout(move |index: usize| {
                    chosen.post(Msg::LayoutChosen(index));
                })
                .on_layout_menu(move |open: bool| {
                    menu.post(Msg::LayoutMenu(output.clone(), open));
                });
            let screen = session_screen(look.screen, move |()| on_submit(), move |()| on_retry())
                .top(bar.into_element())
                .overlay(session_osd(card).into_element())
                .into_element();
            if flat {
                flat_desktop_scope(screen).into_element()
            } else {
                desktop_scope(screen).into_element()
            }
        })
    }

    fn start(&mut self, control: &mut Control<Msg>) {
        self.read_account(&control.poster());
        osd::listen(control.poster());
        indicators::watch(control.poster());
        statusd::listen(control.poster());
        let worker = layouts::Worker::start(control.poster());
        worker.read();
        self.layout_worker = Some(worker);
        control.after(statusd::TICK, Msg::Tick);
    }

    fn locked(&mut self, control: &mut Control<Msg>) {
        eprintln!("bingux-lock: the compositor confirmed the lock");
        self.feed(Event::Secure(true), control);
        control.after(clock::until_next_minute(Moment::now()), Msg::Minute);
        self.publish();
    }

    fn finished(&mut self, control: &mut Control<Msg>) {
        eprintln!("bingux-lock: the compositor ended or refused the lock");
        self.feed(Event::Refused, control);
        self.publish();
    }

    fn key(&mut self, key: &KeyEvent<'_>, _control: &mut Control<Msg>) -> bool {
        use bingux_ui::embed::KeyState;
        // Super+Space cycles the layouts with the menu up while Super is held (`InputSourceSelector.qml`: the shortcut session
        // and the menu's own key handler), and letting go of Super closes it.
        let super_key = matches!(key.keysym, "Super_L" | "Super_R" | "Meta_L" | "Meta_R");
        if key.state == KeyState::Up {
            if super_key && self.layout_cycle.take().is_some() {
                self.publish();
                return true;
            }
            return false;
        }
        if key.keysym == "space" && key.modifiers.logo {
            self.cycle_layout(key.modifiers.shift);
            self.publish();
            return true;
        }
        if let Some(action) = osd::Action::of(key.keysym) {
            // The card comes from the daemon's record, not from the key (`SessionOsd.qml:67-70`).
            osd::run(action);
            return true;
        }
        // The layout menu has the keyboard while it is up (`InputSourceSelector.qml:253`): its rows take the arrows, Return and
        // Escape, and nothing reaches the field.
        if self.layout_menu.is_some() {
            return false;
        }
        let kept = self.edit(key);
        if kept {
            self.publish();
        }
        kept
    }

    fn keyboard_focus(&mut self, output: Option<&str>, _control: &mut Control<Msg>) {
        // The keyboard arrives: the seat may have moved to another layout with it (a layout kept for each window), so read it again.
        if self.focus.is_none()
            && output.is_some()
            && let Some(worker) = &self.layout_worker
        {
            worker.read();
        }
        self.focus = output.map(str::to_owned);
        if self.focus.is_none() {
            // Whoever has the keyboard is not this program: what is half typed goes.
            self.secret.wipe();
        }
        self.publish();
    }

    fn message(&mut self, message: Msg, control: &mut Control<Msg>) {
        match message {
            Msg::Password(generation, event) => {
                if generation == self.password_generation && self.password.is_some() {
                    self.handle_password(event, control);
                }
            }
            Msg::Fingerprint(generation, event) => {
                if generation == self.fingerprint_generation && self.fingerprint.is_some() {
                    self.handle_fingerprint(event, control);
                }
            }
            Msg::Account(account) => self.account = account,
            Msg::Wallpaper(path) => self.wallpaper = path,
            Msg::Biometrics(fingerprint, face) => {
                self.feed(Event::Biometrics { fingerprint, face }, control)
            }
            Msg::Indicators(icons) => self.indicators = icons,
            Msg::Statusd(message) => self.on_statusd(message, statusd::now_ms()),
            Msg::Tick => {
                self.on_tick(statusd::now_ms());
                control.after(statusd::TICK, Msg::Tick);
            }
            Msg::Layouts(layouts) => self.layouts = layouts,
            Msg::LayoutChosen(index) => self.choose_layout(index),
            Msg::LayoutChanged(changed) => {
                self.layout_busy = false;
                let worked = changed.is_some();
                match changed {
                    // The seat's own list, read after it showed the choice: the pill follows it.
                    Some(layouts) => {
                        self.layouts = Some(layouts);
                        self.layout_error = None;
                    }
                    None => {
                        self.layout_error = Some("Could not change keyboard layout".to_owned());
                    }
                }
                // The change a cycle asked for while this one ran goes next (`dispatchSelection`); a failure drops it.
                if let Some(next) = self.layout_next.take().filter(|_| worked) {
                    self.choose_layout(next);
                }
            }
            Msg::LayoutMenu(output, open) => {
                if open {
                    self.layout_menu = Some(output);
                } else if self.layout_menu.as_deref() == Some(output.as_str()) {
                    self.layout_menu = None;
                }
            }
            Msg::Osd(record) => {
                self.requests.show(record, std::time::Instant::now());
                control.after(osd::LIFETIME, Msg::OsdExpire);
            }
            Msg::OsdExpire => self.requests.expire(std::time::Instant::now()),
            Msg::Minute => control.after(clock::until_next_minute(Moment::now()), Msg::Minute),
            Msg::ExitPlayed => self.feed(Event::ExitPlayed, control),
            Msg::Submit => self.submit(),
            Msg::Retry => {
                let effects = self.auth.start();
                self.secret.wipe();
                self.carry_out(effects, control);
            }
        }
        self.publish();
    }

    fn unlock_confirmed(&mut self, control: &mut Control<Msg>) {
        self.feed(Event::UnlockConfirmed, control);
    }

    fn sync_failed(&mut self, control: &mut Control<Msg>) {
        self.feed(Event::SyncFailed, control);
        self.publish();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bingux_statusd_client::monitor::DEFAULT_MONITORS;
    use bingux_statusd_client::record::parse;

    /// A record of the shape the daemon writes: the processor at 42 %, 4 of 8 GiB of memory.
    const RECORD: &str = r#"{"protocolVersion":1,"type":"metrics","cpuPercent":42.0,"memoryTotalBytes":8589934592,"memoryUsedBytes":4294967296,"networkReceiveBytesPerSecond":null,"networkTransmitBytesPerSecond":null,"extra":{"sampledAtMs":1}}"#;

    fn lock() -> Lock {
        let mut lock = Lock::new(Settings {
            flat: true,
            pam_dir: None,
        });
        lock.monitors = DEFAULT_MONITORS.to_vec();
        lock
    }

    fn record() -> FeedMessage {
        FeedMessage::Record(Box::new(parse(RECORD).expect("a record")))
    }

    /// The record of the next sample.
    fn next_record() -> FeedMessage {
        FeedMessage::Record(Box::new(
            parse(&RECORD.replace("\"sampledAtMs\":1", "\"sampledAtMs\":2")).expect("a record"),
        ))
    }

    #[test]
    fn the_bar_has_no_monitor_pill_until_the_feed_has_a_record() {
        let lock = lock();
        let bar = lock.bar(Moment::now());
        assert_eq!(bar.metrics, None);
        assert_eq!(bar.keyboard, None);
    }

    #[test]
    fn a_record_gives_the_pill_its_readings() {
        let mut lock = lock();
        lock.on_statusd(record(), 5_000);
        let bar = lock.bar(Moment::now());
        let readouts = bar.metrics.expect("the pill");
        let shown: Vec<(&str, &str)> = readouts
            .iter()
            .map(|readout| (readout.caption.as_str(), readout.value.as_str()))
            .collect();
        assert_eq!(shown, [("CPU", "42%"), ("RAM", "4.0G")]);
        assert_eq!(bar.keyboard, None, "the feed carries no layouts");
    }

    #[test]
    fn the_layouts_the_seat_tells_give_the_selector_its_rows_and_the_feed_does_not_take_them_away()
    {
        let mut lock = lock();
        let source = |id: &str| bingux_statusd_client::input::Source {
            kind: "xkb".to_owned(),
            id: id.to_owned(),
            short_name: id.to_uppercase(),
            display_name: id.to_owned(),
        };
        lock.layouts = Some(Layouts {
            sources: vec![source("gb"), source("de")],
            current: Some(1),
        });
        let keyboard = lock.bar(Moment::now()).keyboard.expect("the selector");
        assert_eq!(keyboard.choices.len(), 2);
        assert_eq!(keyboard.current, Some(1));
        lock.on_statusd(FeedMessage::Down, 11_000);
        assert!(
            lock.bar(Moment::now()).keyboard.is_some(),
            "a quiet feed is no reason to hide what the seat said"
        );
    }

    #[test]
    fn a_feed_that_went_quiet_takes_the_pill_away_and_a_record_brings_it_back() {
        let mut lock = lock();
        lock.on_statusd(record(), 5_000);
        assert!(lock.bar(Moment::now()).metrics.is_some());
        lock.on_statusd(FeedMessage::Down, 11_000);
        assert_eq!(lock.bar(Moment::now()).metrics, None);
        lock.on_statusd(next_record(), 13_000);
        assert!(lock.bar(Moment::now()).metrics.is_some());
    }

    #[test]
    fn the_tick_moves_the_end_of_the_graphs() {
        let mut lock = lock();
        lock.on_statusd(record(), 5_000);
        lock.on_tick(7_000);
        let readouts = lock.bar(Moment::now()).metrics.expect("the pill");
        assert_eq!(readouts[0].end, 7_000.0);
    }
}
