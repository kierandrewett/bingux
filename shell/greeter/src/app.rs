//! The greeter program: the conversation with bsm wired to the screen (`BsmGreeterShell.qml`, `greeter/BsmGreeterScreen.qml`).
//!
//! [`Greeter`] is the [`LayerApp`] of the client path in `bingux_ui::layer_surface`. It owns the typed answer (one buffer, wiped
//! when it is sent, when the keyboard leaves, when the conversation is cleared and when the program ends) and feeds the screen
//! only what may be shown: the status, the prompt, and the number of dots. What bsm says and what the person does go through
//! [`Machine`] (`machine.rs`), so the behaviour is decided in one place; this file turns its effects into writes, timers and
//! redraws.

use std::collections::HashMap;
use std::path::PathBuf;

use bingux_pam::Secret;
use bingux_ui::desktop::{
    AccountRow, CardView, ClockFace, CornerLead, FieldText, FieldView, GreeterEvent, GreeterView,
    NetworkState, PowerAction, PowerEvent, PowerView, ScreenView, SheetEvent, SheetView,
    desktop_scope, flat_desktop_scope, greeter_screen,
};
use bingux_ui::embed::view::{Color, Element, IntoElement};
use bingux_ui::embed::{KeyEvent, KeyState, Shared};
use bingux_ui::format::Moment;
use bingux_ui::layer_surface::{Control, LayerApp, Output, Poster};
use bingux_ui::style::desktop::SessionLook;
use bsm_proto::state::{AuthIntent, PowerAction as ProtoPower};

use crate::link::{self, Link};
use crate::machine::{Effect, Machine, Timer};
use crate::model::{Availability, ClockFormat};
use crate::{network, progress};

/// The namespace of the greeter's layer surfaces.
pub const NAMESPACE: &str = "bingux-bsm-greeter";
/// A swipe up of more than this many px on the locked screen opens the list of accounts.
const SWIPE_OPEN: f32 = 48.0;

/// How the program is set up.
pub struct Settings {
    /// Draw with the flat palette and no motion: software rendering (`BINGUX_SOFTWARE_RENDERING=1`).
    pub flat: bool,
    /// The control socket of bsm.
    pub socket: PathBuf,
    /// The directory the images bsm published are read from.
    pub cache: PathBuf,
    /// Where the state file goes (`$XDG_RUNTIME_DIR`); no file without one.
    pub runtime: Option<PathBuf>,
}

/// What the program is told.
pub enum Msg {
    /// The socket to bsm came up, went away, or sent a line.
    Link(link::Event),
    /// A timer the machine armed ran out. The number says which arming, so a timer that was disarmed or armed again is dropped.
    Timer(Timer, u64),
    /// The minute changed.
    Minute,
    /// What the network is now.
    Network(NetworkState),
    /// The person did something on the screen.
    Ui(GreeterEvent),
}

/// What every output's root reads: the screen as the primary output draws it, and which output is which.
#[derive(Clone, PartialEq)]
struct Look {
    view: GreeterView,
    /// The output that takes input.
    primary: Option<String>,
    /// The output whose field has the keyboard.
    keyboard: Option<String>,
}

/// The parts of the screen the program holds besides the conversation.
#[derive(Default)]
struct Ui {
    picker_open: bool,
    power_open: bool,
    /// Counts the times the keyboard goes back to the field.
    focus_request: u32,
    /// The field has the keyboard focus.
    field_focus: bool,
    /// The person tabbed away from the field: a letter is for the control that has the focus, not for the field.
    tabbed: bool,
    /// Counts the refusals, each of which shakes the field once.
    shakes: u32,
    /// `(synced, selected)` the last time the screen asked whether to open the list because nothing is selected.
    neutral_seen: Option<(bool, Option<u32>)>,
}

/// The greeter.
pub struct Greeter {
    settings: Settings,
    machine: Machine,
    secret: Secret,
    link: Option<Link>,
    ui: Ui,
    outputs: Vec<String>,
    keyboard: Option<String>,
    network: Option<NetworkState>,
    /// Which arming of each timer is the current one.
    generations: HashMap<Timer, u64>,
    locale_twelve_hour: bool,
    look: Shared<Look>,
    last_state: String,
}

impl Greeter {
    /// A greeter that has not connected yet.
    pub fn new(settings: Settings) -> Self {
        let machine = Machine::new(settings.cache.clone());
        let mut greeter = Self {
            look: Shared::new(Look {
                view: empty_view(),
                primary: None,
                keyboard: None,
            }),
            machine,
            secret: Secret::new(),
            link: None,
            ui: Ui::default(),
            outputs: Vec::new(),
            keyboard: None,
            network: None,
            generations: HashMap::new(),
            locale_twelve_hour: ClockFace::locale_is_twelve_hour(),
            last_state: String::new(),
            settings,
        };
        greeter.publish();
        greeter
    }

    fn primary(&self) -> Option<&String> {
        self.outputs.first()
    }

    /// Whether the greeter has the keyboard on its primary output.
    fn typing(&self) -> bool {
        self.keyboard.is_some() && self.keyboard.as_ref() == self.primary()
    }

    fn secret_text(&self) -> FieldText {
        if self.machine.model.prompt_kind == Some(bsm_proto::control::PromptKind::Visible) {
            FieldText::Visible(self.secret.visible().to_owned())
        } else {
            FieldText::Masked(self.secret.dots())
        }
    }

    /// What the screen shows, from what the greeter knows.
    fn view(&self) -> GreeterView {
        let model = &self.machine.model;
        let user = model.selected_user();
        let appearance = user.map(|user| user.appearance.clone()).unwrap_or_default();
        let twelve = match appearance.clock {
            ClockFormat::Twelve => true,
            ClockFormat::TwentyFour => false,
            ClockFormat::Auto => self.locale_twelve_hour,
        };
        let showing_progress = model.show_progress();
        let intent_unlock = model.intent() == AuthIntent::Unlock;
        let lead = if model.can_switch_user() && !model.unlock_mode() {
            Some(CornerLead::SwitchUser)
        } else if model.unlock_mode()
            && model.selected_uid != model.unlock_uid
            && !model.signing_in()
        {
            model
                .unlock_user()
                .map(|owner| CornerLead::BackTo(owner.display_name.clone()))
        } else {
            None
        };
        GreeterView {
            look: SessionLook {
                light: appearance.light,
                accent: appearance
                    .accent
                    .map(|[red, green, blue]| Color::from_rgb(red, green, blue)),
                reduce_motion: self.settings.flat
                    || model.reduce_motion
                    || appearance.reduce_motion,
                wallpaper_shown: false,
            },
            screen: ScreenView {
                card: CardView {
                    name: user
                        .map(|user| user.display_name.clone())
                        .unwrap_or_default(),
                    picture: model.avatar().map(std::path::Path::to_path_buf),
                    status: if showing_progress {
                        String::new()
                    } else {
                        model.status_line()
                    },
                    error: model.status_line_is_error(),
                    field: FieldView {
                        prompt: model.prompt_placeholder(),
                        text: self.secret_text(),
                        enabled: model.can_submit(),
                        focused: false,
                        submit_label: if intent_unlock { "Unlock" } else { "Sign in" }.to_owned(),
                        backdrop: None,
                    },
                    retry: model.can_retry(),
                    shakes: self.ui.shakes,
                },
                clock: ClockFace::at(Moment::now(), twelve),
                wallpaper: model.wallpaper().map(std::path::Path::to_path_buf),
                leaving: false,
            },
            interactive: true,
            dimmed: self.ui.picker_open,
            busy: (model.busy() && model.connected && !showing_progress).then(|| !model.quiet()),
            show_form: model.synced && user.is_some() && !showing_progress,
            progress: model
                .progress
                .as_ref()
                .filter(|_| showing_progress)
                .map(|launch| progress::view(&launch.model)),
            cancel: model.operation_cancellable(),
            lead,
            network: self.network,
            power_button: model.connected,
            handle: model.unlock_mode() && model.can_switch_user() && !self.ui.picker_open,
            sheet: SheetView {
                open: self.ui.picker_open,
                rows: model
                    .users
                    .iter()
                    .map(|user| AccountRow {
                        uid: user.uid,
                        name: user.display_name.clone(),
                        picture: user.avatar.clone(),
                        status: user.availability.label().to_owned(),
                        running: matches!(
                            user.availability,
                            Availability::RunningLocked | Availability::RunningForeground
                        ),
                        selectable: user.availability.selectable(),
                        selected: model.selected_uid == Some(user.uid),
                    })
                    .collect(),
            },
            power: PowerView {
                open: self.ui.power_open,
            },
            focus_request: self.ui.focus_request,
        }
    }

    /// Writes what the screens show and the state file.
    fn publish(&mut self) {
        let look = Look {
            view: self.view(),
            primary: self.primary().cloned(),
            keyboard: self.keyboard.clone(),
        };
        self.look.set(look);
        self.write_state();
    }

    /// The non-secret state, for a harness or an administrator: booleans, ids and phases (`bsm-greeter-state.json`).
    fn write_state(&mut self) {
        let Some(runtime) = &self.settings.runtime else {
            return;
        };
        let text = format!("{}\n", self.machine.state_json());
        if text == self.last_state {
            return;
        }
        let path = runtime.join("bsm-greeter-state.json");
        let part = runtime.join(".bsm-greeter-state.json.part");
        if std::fs::write(&part, &text)
            .and_then(|()| std::fs::rename(&part, &path))
            .is_ok()
        {
            self.last_state = text;
        }
    }

    /// Takes the keyboard back to the field: after a prompt opens, an answer is cleared or refused, a panel closes.
    fn focus_prompt(&mut self) {
        self.ui.focus_request = self.ui.focus_request.wrapping_add(1);
        self.ui.tabbed = false;
    }

    /// With accounts but none selected, the list is the whole screen. It opens when the selection changes to none or the first
    /// snapshot comes, and a person may dismiss it. With no accounts there is nothing to list: it closes, and the screen says
    /// so.
    fn open_picker_when_neutral(&mut self) {
        let model = &self.machine.model;
        if model.users.is_empty() {
            self.ui.picker_open = false;
        }
        let key = (model.synced, model.selected_uid);
        if self.ui.neutral_seen == Some(key) {
            return;
        }
        self.ui.neutral_seen = Some(key);
        if model.synced && model.selected_user().is_none() && !model.users.is_empty() {
            self.ui.picker_open = true;
        }
    }

    fn neutral(&self) -> bool {
        let model = &self.machine.model;
        model.synced && model.selected_user().is_none() && !model.users.is_empty()
    }

    /// Carries out what the machine asked for.
    fn apply(&mut self, effects: Vec<Effect>, control: &mut Control<Msg>) {
        for effect in effects {
            match effect {
                Effect::Send(outgoing) => {
                    let line = outgoing.line();
                    if let Some(link) = &self.link {
                        let _ = link.write(&line);
                    }
                }
                Effect::Arm(timer, delay) => {
                    let generation = self.generations.entry(timer).or_insert(0);
                    *generation += 1;
                    control.after(delay, Msg::Timer(timer, *generation));
                }
                Effect::Disarm(timer) => {
                    *self.generations.entry(timer).or_insert(0) += 1;
                }
                Effect::Rejected => {
                    self.ui.shakes = self.ui.shakes.wrapping_add(1);
                    self.secret.wipe();
                    self.focus_prompt();
                }
                Effect::SecretsCleared => {
                    self.secret.wipe();
                    // A live change to "no account selected" leaves the list open: it is the whole screen.
                    if !self.neutral() {
                        self.ui.picker_open = false;
                    }
                    self.focus_prompt();
                }
                Effect::PromptOpened => self.focus_prompt(),
                Effect::Log(text) => eprintln!("bingux-bsm-greeter: {text}"),
            }
        }
        self.open_picker_when_neutral();
        self.publish();
    }

    /// Sends what is typed to bsm, once, and empties the field first (`AuthCard.submit`).
    fn submit(&mut self, control: &mut Control<Msg>) {
        if !self.machine.model.can_submit() {
            return;
        }
        let answer = self.secret.into_bytes();
        let effects = self.machine.respond(answer);
        self.apply(effects, control);
    }

    /// Whether `key` is one the field takes, and what it does to the typed answer. `false` leaves it to the root (Tab moves
    /// between the controls).
    fn edit(&mut self, key: &KeyEvent<'_>, control: &mut Control<Msg>) -> bool {
        if !self.machine.model.can_submit() || !self.typing() {
            return false;
        }
        // The person tabbed to another control: letters and Return are for it.
        if self.ui.tabbed && !self.ui.field_focus {
            return false;
        }
        if key.modifiers.ctrl || key.modifiers.alt || key.modifiers.logo {
            return false;
        }
        match key.keysym {
            "Return" | "KP_Enter" => {
                self.submit(control);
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

    fn close_panels(&mut self) -> bool {
        let open = self.ui.picker_open || self.ui.power_open;
        self.ui.picker_open = false;
        self.ui.power_open = false;
        if open {
            self.focus_prompt();
        }
        open
    }

    fn event(&mut self, event: GreeterEvent, control: &mut Control<Msg>) {
        let effects = match event {
            GreeterEvent::Submit => {
                self.submit(control);
                return;
            }
            GreeterEvent::Retry
            | GreeterEvent::Progress(bingux_ui::desktop::ProgressAction::Retry) => {
                self.secret.wipe();
                self.focus_prompt();
                self.machine.retry()
            }
            GreeterEvent::OpenAccounts => {
                self.ui.picker_open = true;
                Vec::new()
            }
            GreeterEvent::BackToOwner => match self.machine.model.unlock_uid {
                Some(owner) => self.machine.select_user(owner),
                None => Vec::new(),
            },
            GreeterEvent::Swipe(travelled) => {
                self.machine.model.gesture = format!("swipe {}", travelled.round() as i64);
                if travelled < -SWIPE_OPEN {
                    self.ui.picker_open = true;
                }
                Vec::new()
            }
            GreeterEvent::TogglePower => {
                self.ui.power_open = !self.ui.power_open;
                Vec::new()
            }
            GreeterEvent::Cancel => self.machine.cancel_operation(),
            GreeterEvent::Progress(bingux_ui::desktop::ProgressAction::Back) => {
                let effects = self.machine.back_to_accounts();
                self.ui.picker_open = true;
                effects
            }
            GreeterEvent::Progress(bingux_ui::desktop::ProgressAction::Power) => {
                self.ui.power_open = true;
                Vec::new()
            }
            GreeterEvent::Sheet(SheetEvent::Choose(uid)) => {
                self.ui.picker_open = false;
                self.focus_prompt();
                self.machine.select_user(uid)
            }
            GreeterEvent::Sheet(SheetEvent::Dismiss) => {
                self.ui.picker_open = false;
                self.focus_prompt();
                Vec::new()
            }
            GreeterEvent::Power(PowerEvent::Request(action)) => {
                self.ui.power_open = false;
                self.focus_prompt();
                self.machine.power(match action {
                    PowerAction::Suspend => ProtoPower::Suspend,
                    PowerAction::Restart => ProtoPower::Reboot,
                    PowerAction::ShutDown => ProtoPower::PowerOff,
                })
            }
            GreeterEvent::Power(PowerEvent::Dismiss) => {
                self.ui.power_open = false;
                self.focus_prompt();
                Vec::new()
            }
            GreeterEvent::FieldFocus(held) => {
                self.ui.field_focus = held;
                if held {
                    self.ui.tabbed = false;
                }
                Vec::new()
            }
        };
        self.apply(effects, control);
    }
}

/// The screen before bsm has said anything.
fn empty_view() -> GreeterView {
    GreeterView {
        look: SessionLook::default(),
        screen: ScreenView {
            card: CardView {
                name: String::new(),
                picture: None,
                status: "Waiting for the session manager".to_owned(),
                error: false,
                field: FieldView {
                    prompt: "Password".to_owned(),
                    text: FieldText::Masked(0),
                    enabled: false,
                    focused: false,
                    submit_label: "Sign in".to_owned(),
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
        interactive: true,
        dimmed: false,
        busy: None,
        show_form: false,
        progress: None,
        cancel: false,
        lead: None,
        network: None,
        power_button: false,
        handle: false,
        sheet: SheetView {
            open: false,
            rows: Vec::new(),
        },
        power: PowerView { open: false },
        focus_request: 0,
    }
}

impl LayerApp for Greeter {
    type Message = Msg;

    fn root(&mut self, output: &Output, poster: &Poster<Msg>) -> Box<dyn Fn() -> Element> {
        eprintln!(
            "bingux-bsm-greeter: output {}: surface {}x{} at scale {}",
            output.name, output.size.0, output.size.1, output.scale
        );
        let look = self.look.clone();
        let name = output.name.clone();
        let flat = self.settings.flat;
        let poster = poster.clone();
        Box::new(move || {
            let state = look.use_value();
            let mut view = state.view;
            view.interactive = state.primary.as_deref() == Some(name.as_str());
            view.screen.card.field.focused =
                view.interactive && state.keyboard.as_deref() == Some(name.as_str());
            let poster = poster.clone();
            let screen = greeter_screen(view, move |event: GreeterEvent| {
                poster.post(Msg::Ui(event));
            });
            if flat {
                flat_desktop_scope(screen).into_element()
            } else {
                desktop_scope(screen).into_element()
            }
        })
    }

    fn start(&mut self, control: &mut Control<Msg>) {
        let poster = control.poster();
        let link_poster = poster.clone();
        self.link = Some(Link::start(self.settings.socket.clone(), move |event| {
            link_poster.post(Msg::Link(event))
        }));
        let network_poster = poster;
        network::watch(move |state| network_poster.post(Msg::Network(state)));
        control.after(ClockFace::until_next_minute(Moment::now()), Msg::Minute);
    }

    fn outputs(&mut self, outputs: &[String], _control: &mut Control<Msg>) {
        self.outputs = outputs.to_vec();
        self.open_picker_when_neutral();
        self.publish();
    }

    fn key(&mut self, key: &KeyEvent<'_>, control: &mut Control<Msg>) -> bool {
        if key.state == KeyState::Up {
            return false;
        }
        if key.keysym == "Escape" && self.close_panels() {
            self.publish();
            return true;
        }
        if self.ui.picker_open || self.ui.power_open {
            return false;
        }
        if matches!(key.keysym, "Tab" | "ISO_Left_Tab" | "KP_Tab") {
            self.ui.tabbed = true;
            return false;
        }
        let kept = self.edit(key, control);
        if kept {
            self.publish();
        }
        kept
    }

    fn keyboard_focus(&mut self, output: Option<&str>, _control: &mut Control<Msg>) {
        self.keyboard = output.map(str::to_owned);
        if self.keyboard.is_none() {
            // Whoever has the keyboard is not this program: what is half typed goes.
            self.secret.wipe();
        }
        self.publish();
    }

    fn message(&mut self, message: Msg, control: &mut Control<Msg>) {
        match message {
            Msg::Link(link::Event::Connected) => {
                let effects = self.machine.connected();
                self.apply(effects, control);
            }
            Msg::Link(link::Event::Disconnected) => {
                let effects = self.machine.disconnected();
                self.apply(effects, control);
            }
            Msg::Link(link::Event::Line(line)) => {
                let effects = self.machine.line(&line);
                self.apply(effects, control);
            }
            Msg::Timer(timer, generation) => {
                if self.generations.get(&timer).copied().unwrap_or(0) == generation {
                    let effects = self.machine.timer(timer);
                    self.apply(effects, control);
                }
            }
            Msg::Minute => {
                control.after(ClockFace::until_next_minute(Moment::now()), Msg::Minute);
                self.publish();
            }
            Msg::Network(state) => {
                self.network = Some(state);
                self.publish();
            }
            Msg::Ui(event) => self.event(event, control),
        }
    }
}
