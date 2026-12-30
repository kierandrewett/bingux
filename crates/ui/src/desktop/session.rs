//! The lock screen's pieces: `auth/AuthClock.qml`, `auth/UserAvatar.qml`, the response field and the account card of
//! `auth/AuthCard.qml`, `SessionLink.qml`, and the background of `auth/BackgroundView.qml`.
//!
//! They are views. What the screen knows (the status, the prompt, how many characters are typed) comes in as plain data,
//! and what the person does goes out as events: a typed secret is never in the tree. The program that hosts the screen
//! keeps the secret in a buffer of its own, edits it from the keys it hears, and passes only [`FieldText`] here: the
//! number of dots, or, for a prompt whose answer is shown, the text.
//!
//! What moves a whole piece (the clock and the card sliding in, the picture's zoom, the fades) is the host's: it moves
//! nodes. What moves inside one is repainted here: the shake of a refused field, the pulse of a new status line, the outline
//! of a field taking the keyboard, the caret. Every motion is 0 ms under reduced motion.

use bytes::Bytes;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::time::Duration;

use freya::animation::*;
use freya::prelude::*;

use super::bar::{BarState, bar_control_surface, desk_icon_button, pill};
use super::count::animated_count;
use super::menu::{DeskMenu, DeskMenuAt, desk_menu, desk_menu_content, desk_menu_item};
use super::osd::{OsdReading, osd_card};
use super::popup::ChromeDraw;
use super::readouts::{MetricReadout, metric_readouts};
use super::symbolic::symbolic_icon;
use super::tooltip::{AnchorRect, tooltip_bubble};
use crate::component::ComponentName;
use crate::controls::path_label::text_width;
use crate::controls::press::use_press;
use crate::format::{Date, DatePart, HourCycle, Moment, Time, TimePrecision, Zone};
use crate::layers;
use crate::motion::{use_cycle, use_cycle_while, use_tween_eased, use_tween_with};
use crate::shell::overlays::use_overlays;
use crate::style::desktop::{
    CLOCK_LINE_SCALE, SessionLook, SessionPalette, avatar_lifted, mix_colour, outlined_frame,
};
pub use crate::style::desktop::{CLOCK_TIME, monogram_colours, monogram_hue};
use crate::style::*;
use crate::surface::{is_activation_key, tokens_now, use_enabled, use_tokens};
use crate::theme::{SharedTokens, Tokens};
use crate::typography::TextStyle;

/// The width of the response field (`AuthCard.qml:195`).
pub const FIELD_WIDTH: f32 = 200.0;
/// Its height (`AuthCard.qml:196`).
pub const FIELD_HEIGHT: f32 = 32.0;
/// The room left of the text in the field (`Theme.padding`, `AuthCard.qml:209`).
const FIELD_LEFT: f32 = 12.0;
/// The room right of the text, where the submit arrow sits (`AuthCard.qml:210`).
const FIELD_RIGHT: f32 = 32.0;
/// The submit arrow's disc (`AuthCard.qml:275-276`) and its distance from the field's right edge (`:273`).
const ARROW: f32 = 24.0;
const ARROW_INSET: f32 = 4.0;
/// The avatar's size on the lock (`AuthCard.qml:85`).
pub const AVATAR_SIZE: f32 = 72.0;
/// The widest the account card is (`AuthScreen.qml:315`).
pub const SESSION_CARD_WIDTH: f32 = 480.0;
/// A link's height (`SessionLink.qml:350`).
const LINK_HEIGHT: f32 = 28.0;
/// The room a link's label has to itself: 10 px each side (`SessionLink.qml:349`).
const LINK_PAD: f32 = 20.0;
/// A link's icon (`Theme.iconSize`) and the gap between the icon and the text (`SessionLink.qml:142, 146`).
const LINK_ICON: f32 = 16.0;
const LINK_GAP: f32 = 6.0;
/// The blink of the caret: a whole period, as Qt's default cursor flash time (`QStyleHints::cursorFlashTime`).
const CARET_PERIOD_MS: u64 = 1060;

/// The text of the field: dots, or what is typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldText {
    /// A hidden answer, as this many bullets.
    Masked(usize),
    /// An answer that is shown as it is typed.
    Visible(String),
}

impl FieldText {
    fn is_empty(&self) -> bool {
        match self {
            Self::Masked(count) => *count == 0,
            Self::Visible(text) => text.is_empty(),
        }
    }

    fn shown(&self) -> String {
        match self {
            Self::Masked(count) => "\u{2022}".repeat(*count),
            Self::Visible(text) => text.clone(),
        }
    }
}

/// What the response field shows (`AuthCard.qml:190-291`).
#[derive(Clone, Debug, PartialEq)]
pub struct FieldView {
    /// The word in the empty field: the prompt of the stack, or "Password".
    pub prompt: String,
    /// What is typed.
    pub text: FieldText,
    /// Whether an answer can be sent (`canSubmit`): a disabled field is drawn at 0.55.
    pub enabled: bool,
    /// Whether the field has the keyboard.
    pub focused: bool,
    /// The name of the submit arrow for assistive technology ("Unlock").
    pub submit_label: String,
    /// The wallpaper to blur behind the glass, which the screen sets when it has one and the palette is not flat. A field on
    /// its own has none and shows the tint alone.
    pub backdrop: Option<FieldBackdrop>,
}

/// The picture behind the lock screen, as the field needs it to draw the part of it behind its glass (`SessionGlass.qml`): the
/// wallpaper, and the size of the screen it is cover-fitted to.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldBackdrop {
    /// The wallpaper.
    pub picture: PathBuf,
    /// The screen's size, so that the field can place the picture where the screen draws it.
    pub screen: (f32, f32),
}

/// The account card's content (`AuthCard.qml`).
#[derive(Clone, Debug, PartialEq)]
pub struct CardView {
    /// The name under the picture.
    pub name: String,
    /// The account's picture, if it has one.
    pub picture: Option<PathBuf>,
    /// The line under the name.
    pub status: String,
    /// Whether the status is an error.
    pub error: bool,
    /// The response field.
    pub field: FieldView,
    /// Whether "Try again" shows.
    pub retry: bool,
    /// How many times a refusal asked for the shake. A new count shakes the field once.
    pub shakes: u32,
}

/// The hash a status line pulses on.
pub(super) fn key_of(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// Progress from 0 to 1 over `ms`, starting again when `key` changes. 1 when `ms` is 0.
pub(super) fn use_run(key: u64, ms: u64) -> f32 {
    let animation = use_animation_with_dependencies(&(key, ms.max(1)), |conf, &(_, ms)| {
        conf.on_creation(OnCreation::Run);
        conf.on_change(OnChange::Rerun);
        AnimNum::new(0.0, 1.0)
            .time(ms)
            .function(Function::Linear)
            .ease(Ease::In)
    });
    if ms == 0 {
        1.0
    } else {
        animation.get().value()
    }
}

/// The look the session components are drawn in, shared down the tree by [`session_look`].
#[derive(Clone, Copy)]
struct LookState(State<SessionLook>);

/// The look of the session screen this component is in: the account's when [`session_look`] is above it, the lock's (dark
/// ink, the shell's accent) when it is not.
pub(super) fn use_session_look() -> SessionLook {
    use_try_consume::<LookState>()
        .map(|state| state.0.read().clone())
        .unwrap_or_default()
}

/// The palette of [`use_session_look`].
pub(super) fn use_session_palette(tokens: &Tokens) -> SessionPalette {
    SessionPalette::look(tokens, &use_session_look())
}

/// The tint behind the screen for the look in use.
pub(super) fn use_session_tint(tokens: &Tokens) -> (Color, Color) {
    SessionPalette::tint_for(tokens, &use_session_look())
}

/// Draws `child` in the look of an account's login screen: its colour scheme (dark ink over no picture in the light one), its
/// accent for the tint behind the screen, and reduced motion when it, the shell or the policy asks. Put it inside
/// [`desktop_scope`](super::desktop_scope) or [`flat_desktop_scope`](super::flat_desktop_scope), which it reads the tokens
/// of. Without it a session component has the lock's look.
pub fn session_look(look: SessionLook, child: impl Into<Element>) -> SessionLookScope {
    SessionLookScope {
        look,
        child: child.into(),
    }
}

/// See [`session_look`].
#[derive(PartialEq)]
pub struct SessionLookScope {
    look: SessionLook,
    child: Element,
}

impl Component for SessionLookScope {
    fn render(&self) -> impl IntoElement {
        let window = use_consume::<SharedTokens>();
        let own_look = use_hook(|| State::create(self.look.clone()));
        use_provide_context(|| LookState(own_look));
        let motion = move |look: &SessionLook| {
            let mut tokens = *window.0.peek();
            tokens.reduced_motion |= look.reduce_motion;
            tokens
        };
        let own_tokens = use_hook(|| State::create(motion(&self.look)));
        use_provide_context(|| SharedTokens(own_tokens));
        use_side_effect_with_deps(&self.look, move |look: &SessionLook| {
            let mut own_look = own_look;
            let mut own_tokens = own_tokens;
            own_look.set_if_modified(look.clone());
            own_tokens.set_if_modified(motion(look));
        });
        rect().child(self.child.clone())
    }
}

// ---- The clock ---------------------------------------------------------------------------------------------------------

/// What the clock says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClockFace {
    /// `ddd d MMM`: "Sun 20 Dec".
    pub date: String,
    /// `HH:mm`, or the hour without a leading zero and `:mm` on a 12 hour clock.
    pub time: String,
    /// "AM" or "PM" on a 12 hour clock.
    pub period: Option<String>,
}

impl ClockFace {
    /// Whether the locale writes times on a 12 hour clock: whether 13:05 comes out without a 13 in it (`AuthTheme.qml:28`).
    pub fn locale_is_twelve_hour() -> bool {
        !Time::of_day(13, 5, 0)
            .precision(TimePrecision::Minutes)
            .hour_cycle(HourCycle::Locale)
            .format()
            .contains("13")
    }

    /// The face at `moment` on the system's clock: the date as `ddd d MMM`, the time as `HH:mm`, or on a 12 hour clock the hour
    /// without a leading zero and the period beside it (`AuthClock.qml:13-21`).
    pub fn at(moment: Moment, twelve_hour: bool) -> Self {
        let civil = Zone::Local.civil(moment);
        let date = Date::new(moment)
            .part(DatePart::DayMonth)
            .weekday()
            .medium()
            .format();
        if !twelve_hour {
            return Self {
                date,
                time: format!("{:02}:{:02}", civil.hour, civil.minute),
                period: None,
            };
        }
        let hour = match civil.hour % 12 {
            0 => 12,
            hour => hour,
        };
        // The period is what the locale writes around the digits of a 12 hour time: "PM", "pm", or a word in another language.
        let written = Time::of_day(civil.hour, civil.minute, 0)
            .precision(TimePrecision::Minutes)
            .hour_cycle(HourCycle::Hours12)
            .format();
        let period: String = written
            .chars()
            .filter(|character| !character.is_ascii_digit() && *character != ':')
            .collect::<String>()
            .trim()
            .to_owned();
        Self {
            date,
            time: format!("{hour}:{:02}", civil.minute),
            period: (!period.is_empty()).then_some(period),
        }
    }

    /// How long until the clock's minute changes: the next time the face needs drawing.
    pub fn until_next_minute(moment: Moment) -> Duration {
        let into = moment.unix_seconds().rem_euclid(60) as u64;
        Duration::from_secs(60 - into)
    }
}

/// The date's style (`AuthClock.qml:341-345`): 20 px semibold.
pub(super) const CLOCK_DATE: TextStyle = TextStyle {
    size: TextSize::Lead,
    ..DESK_TEXT_STRONG
};
/// The period's style (`AuthClock.qml:358-362`): semibold, beside the time.
const CLOCK_PERIOD: TextStyle = TextStyle {
    size: TextSize::ClockPeriod,
    ..DESK_TEXT_STRONG
};

/// The room between the time and its period (`AuthClock.qml:337-368`).
const PERIOD_GAP: f32 = 8.0;

/// The date and the time (`AuthClock.qml`).
pub fn session_clock(face: ClockFace) -> SessionClock {
    SessionClock { face }
}

/// See [`session_clock`].
#[derive(Clone, PartialEq)]
pub struct SessionClock {
    face: ClockFace,
}

impl Component for SessionClock {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let palette = use_session_palette(&tokens);
        let face = &self.face;
        let shadowed = !tokens.reduce_transparency;
        let date = CLOCK_DATE
            .label_filled(&tokens, face.date.clone(), palette.ink.with_af32(0.9))
            .max_lines(1);
        let time_width = text_width(&face.time, CLOCK_TIME);
        // Qt shortens the time's box and leaves its glyphs where the full line puts them, so the label keeps the natural line
        // and hangs below the short box (`AuthClock.qml:354`).
        let time_line = CLOCK_TIME.line() * CLOCK_LINE_SCALE;
        let time = CLOCK_TIME
            .label_filled(&tokens, face.time.clone(), palette.ink)
            .max_lines(1);
        // The time stays centred; the period hangs off its right edge on the same baseline (`AuthClock.qml:337-368`).
        let period_drop = CLOCK_TIME.ascent() - CLOCK_PERIOD.ascent();
        let time_box = rect()
            .width(Size::px(time_width))
            .height(Size::px(time_line))
            .child(time)
            .maybe_child(face.period.as_ref().map(|period| {
                rect()
                    .position(
                        Position::new_absolute()
                            .left(time_width + PERIOD_GAP)
                            .top(period_drop),
                    )
                    .child(
                        CLOCK_PERIOD
                            .label_filled(&tokens, period.clone(), palette.ink.with_af32(0.8))
                            .max_lines(1),
                    )
            }));
        rect()
            .component("SessionClock")
            .a11y_role(AccessibilityRole::Label)
            .a11y_alt(match &face.period {
                Some(period) => format!("{}, {} {}", face.date, face.time, period),
                None => format!("{}, {}", face.date, face.time),
            })
            .maybe(shadowed, |clock| {
                clock.text_shadow(TextShadow::new(palette.clock_shadow, (0.0, 4.0), 6.0))
            })
            .tw(
                &tokens,
                &[flex_col(), items(Align::Center), gap(Space::new(2.0, 2.0))],
            )
            .child(date)
            .child(time_box)
    }
}

// ---- The avatar ---------------------------------------------------------------------------------------------------------

/// The monogram's letters: the first letters of the first and the last word, upper-case; one word gives one letter
/// (`UserAvatar.qml:274-281`).
pub fn initials(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    let first = words.first().and_then(|word| word.chars().next());
    let last = if words.len() > 1 {
        words.last().and_then(|word| word.chars().next())
    } else {
        None
    };
    first
        .into_iter()
        .chain(last)
        .flat_map(char::to_uppercase)
        .collect()
}

/// The account's picture in a circle of `size` px, or a monogram (`UserAvatar.qml`).
pub fn session_avatar(name: impl Into<String>, picture: Option<PathBuf>) -> SessionAvatar {
    SessionAvatar {
        name: name.into(),
        picture,
        size: AVATAR_SIZE,
    }
}

/// See [`session_avatar`].
#[derive(Clone, PartialEq)]
pub struct SessionAvatar {
    name: String,
    picture: Option<PathBuf>,
    size: f32,
}

impl SessionAvatar {
    /// The diameter in px; 72 on the lock.
    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }
}

impl Component for SessionAvatar {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let palette = use_session_palette(&tokens);
        let size = self.size;
        let letters = initials(&self.name);
        let (top, bottom) = monogram_colours(&self.name);
        let single = letters.chars().count() < 2;
        let letter_style = TextStyle {
            size: TextSize::Lg,
            tracking: if single { 0.0 } else { -1.0 },
            ..DESK_TEXT_MEDIUM
        };
        let monogram = gradient_fill(
            rect()
                .width(Size::fill())
                .height(Size::fill())
                .tw(&tokens, &[center()]),
            LinearGradient::new()
                .angle(0.0)
                .stop(GradientStop::new(top, 0.0))
                .stop(GradientStop::new(bottom, 100.0)),
        )
        .child(
            letter_style
                .label_filled(&tokens, letters, palette.ink)
                // ui-lint: allow(the letter is a fraction of the avatar's diameter, which the host chooses)
                .font_size((size * if single { 0.42 } else { 0.36 }).round())
                .max_lines(1),
        );
        let picture: Element = match &self.picture {
            Some(path) => {
                let fallback = monogram.clone().into_element();
                ImageViewer::new(path.clone())
                    .width(Size::fill())
                    .height(Size::fill())
                    .aspect_ratio(AspectRatio::Max)
                    .image_cover(ImageCover::Center)
                    .loading_placeholder(fallback.clone())
                    .error_renderer(move |_: String| fallback.clone())
                    .into()
            }
            None => monogram.into_element(),
        };
        let ring = outlined_frame(
            rect().width(Size::fill()).height(Size::fill()),
            size / 2.0,
            palette.avatar_ring,
            None,
        );
        rect()
            .component("SessionAvatar")
            .a11y_role(AccessibilityRole::Image)
            .a11y_alt(self.name.clone())
            .width(Size::px(size))
            .height(Size::px(size))
            .tw(&tokens, &[rounded(Radius::Pill)])
            .maybe(!tokens.reduce_transparency, |avatar| {
                avatar_lifted(avatar, &palette)
            })
            .child(
                rect()
                    .width(Size::fill())
                    .height(Size::fill())
                    .tw(&tokens, &[rounded(Radius::Pill), clip()])
                    .child(picture),
            )
            .child(ring.position(Position::new_absolute().top(0.0).left(0.0)))
    }
}

// ---- The link ------------------------------------------------------------------------------------------------------------

/// A quiet text button for the lock and the login (`SessionLink.qml`): no surface at rest, a translucent white pill on hover,
/// keyboard focus and press. It may carry an icon before its text (the login's session link).
pub fn session_link(text: impl Into<String>, on_press: impl Into<EventHandler<()>>) -> SessionLink {
    SessionLink {
        text: text.into(),
        icon: None,
        enabled: true,
        on_press: on_press.into(),
    }
}

/// See [`session_link`].
#[derive(PartialEq)]
pub struct SessionLink {
    text: String,
    icon: Option<String>,
    enabled: bool,
    on_press: EventHandler<()>,
}

impl SessionLink {
    /// The icon before the text, by name (`SessionLink.qml:144-151`: 16 px, 6 px from the text).
    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// A link that is not enabled takes no press and no keyboard, and looks as it does at rest.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

impl Component for SessionLink {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let palette = use_session_palette(&tokens);
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let press = use_press();
        let enabled = self.enabled;
        let on_press = self.on_press.clone();
        let key_press = self.on_press.clone();
        let focused = enabled && focus() == Focus::Keyboard;
        let fill_colour = if !enabled {
            palette.link_rest
        } else if pressing() {
            palette.link_pressed
        } else if hovering() || focused {
            palette.link_hover
        } else {
            palette.link_rest
        };
        let label = DESK_SMALL
            .label_filled(&tokens, self.text.clone(), palette.ink)
            .max_lines(1);
        // The icon sits 6 px before the text, in a row that is centred in the face (`SessionLink.qml:140-171`).
        let icon_room = if self.icon.is_some() {
            LINK_ICON + LINK_GAP
        } else {
            0.0
        };
        let content = rect()
            .tw(
                &tokens,
                &[
                    flex_row(),
                    items(Align::Center),
                    gap(Space::new(LINK_GAP, LINK_GAP)),
                ],
            )
            .maybe_child(self.icon.as_ref().map(|name| {
                symbolic_icon(name.clone())
                    .size(IconSize::Control)
                    .colour(palette.ink)
            }))
            .child(label);
        let face = rect()
            .width(Size::px(
                text_width(&self.text, DESK_SMALL) + LINK_PAD + icon_room,
            ))
            .height(Size::px(LINK_HEIGHT))
            .tw(
                &tokens,
                &[center(), rounded(Radius::Pill), fill(fill_colour)],
            )
            .child(content);
        let face = if focused {
            outlined_frame(face, LINK_HEIGHT / 2.0, palette.link_ring, None)
        } else {
            face
        };
        face.component("SessionLink")
            .a11y_id(a11y_id)
            .a11y_focusable(use_enabled(enabled))
            .a11y_enabled(enabled)
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(self.text.clone())
            .on_pointer_enter(move |_| hovering.set(true))
            .on_pointer_leave(move |_| {
                hovering.set(false);
                pressing.set_if_modified(false);
            })
            .on_pointer_down(move |event: Event<PointerEventData>| {
                event.stop_propagation();
                pressing.set(true);
                press.begin(&event, None);
            })
            .on_global_pointer_move(move |event: Event<PointerEventData>| press.moved(&event))
            .on_global_pointer_up(move |_| {
                press.release();
                pressing.set_if_modified(false);
            })
            .on_press(move |event: Event<PressEventData>| {
                event.stop_propagation();
                if enabled && press.tap(&event) {
                    on_press.call(());
                }
            })
            .on_key_down(move |event: Event<KeyboardEventData>| {
                // `SessionLink.qml` is an `AbstractButton`: Space activates it and Return does not.
                if enabled && matches!(&event.key, Key::Character(text) if text == " ") {
                    event.stop_propagation();
                    key_press.call(());
                }
            })
    }
}

// ---- The field ---------------------------------------------------------------------------------------------------------

/// The field's text style: 13 px (`Theme.fontSmall + 1`, `AuthCard.qml:205`).
/// The blur of the wallpaper behind the field: `MultiEffect` with `blur: 1`, `blurMax: 48` and `blurMultiplier: 1.2`
/// (`SessionGlass.qml:53-61`) is a Gaussian of about a third of 48 x 1.2 px.
pub(super) const FIELD_BLUR: f32 = 19.0;
/// The saturation the effect adds (`SessionGlass.qml:61`).
pub(super) const FIELD_SATURATION: f32 = 0.15;
const FIELD_TEXT: TextStyle = TextStyle {
    size: TextSize::Sm,
    ..DESK_TEXT
};

/// The response field of the lock (`AuthCard.qml:190-291`): a glass pill with the answer as dots, a caret while it has the
/// keyboard, the prompt where nothing is typed, and an arrow that sends the answer once there is one.
pub fn session_field(view: FieldView, on_submit: impl Into<EventHandler<()>>) -> SessionField {
    SessionField {
        view,
        on_submit: on_submit.into(),
        focus: None,
    }
}

/// How a field that takes part in the keyboard focus is asked and heard.
#[derive(PartialEq)]
struct FieldFocus {
    request: u32,
    on_focus: EventHandler<bool>,
}

/// See [`session_field`].
#[derive(PartialEq)]
pub struct SessionField {
    view: FieldView,
    on_submit: EventHandler<()>,
    focus: Option<FieldFocus>,
}

impl SessionField {
    /// Makes the field a stop of the keyboard focus (Tab reaches it, and so does a press on it), as the login screen's is. Each
    /// new `request` takes the focus to it, and `on_focus` hears when it gains or loses it. The lock's field is not one: the
    /// lock's program keeps every key itself.
    pub fn focusable(mut self, request: u32, on_focus: impl Into<EventHandler<bool>>) -> Self {
        self.focus = Some(FieldFocus {
            request,
            on_focus: on_focus.into(),
        });
        self
    }
}

impl Component for SessionField {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let palette = use_session_palette(&tokens);
        let view = &self.view;
        // A field that cannot take an answer is drawn at 0.55 (`AuthCard.qml:198-199`): every colour of it, so that what lies behind
        // it shows through as it does through a group at that opacity.
        let dim = |colour: Color| {
            if view.enabled {
                colour
            } else {
                colour.with_af32(f32::from(colour.a()) / 255.0 * 0.55)
            }
        };
        let mut pressing = use_state(|| false);
        let mut at = use_state(|| (0.0_f32, 0.0_f32));
        let press = use_press();
        let a11y_id = use_a11y();
        let held = use_focus(a11y_id);
        let arrow_id = use_a11y();
        let arrow_focus = use_focus(arrow_id);
        let focusable = self.focus.is_some();
        let request = self.focus.as_ref().map_or(0, |focus| focus.request);
        use_side_effect_with_deps(
            &(request, focusable),
            move |&(_, focusable): &(u32, bool)| {
                if focusable {
                    a11y_id.request_focus();
                }
            },
        );
        let on_focus = self.focus.as_ref().map(|focus| focus.on_focus.clone());
        use_side_effect_with_deps(
            &(held().is_focused(), focusable),
            move |&(held, focusable): &(bool, bool)| {
                if focusable && let Some(on_focus) = &on_focus {
                    on_focus.call(held);
                }
            },
        );
        // A field that takes part in the focus shows it only while the keyboard is on this output and the field has it.
        let focused = if focusable {
            view.focused && held().is_focused()
        } else {
            view.focused
        };

        let motion = DeskMotion::Quick.duration(&tokens);
        let focus_now = if focused { 1.0 } else { 0.0 };
        let focus = use_tween_with(focus_now, focus_now, motion, Function::Linear);
        let outline = dim(mix_colour(
            palette.glass_outline,
            palette.glass_outline_focus,
            focus,
        ));

        // The caret blinks while the field has the keyboard and can take an answer. Under reduced motion it stands still.
        let phase = use_cycle(CARET_PERIOD_MS);
        let blink_on = tokens.reduced_motion || phase < 0.5;
        let caret_shown = focused && view.enabled && blink_on;

        let shown = view.text.shown();
        let room = FIELD_WIDTH - FIELD_LEFT - FIELD_RIGHT;
        let text_end = text_width(&shown, FIELD_TEXT);
        let empty = view.text.is_empty();

        let text_layer = rect()
            .position(Position::new_absolute().top(0.0).left(FIELD_LEFT))
            .width(Size::px(room))
            .height(Size::px(FIELD_HEIGHT))
            .tw(&tokens, &[clip(), justify(Align::Center)])
            .maybe_child((!empty).then(|| {
                FIELD_TEXT
                    .label_filled(&tokens, shown.clone(), dim(palette.ink))
                    .max_lines(1)
            }))
            .maybe_child(empty.then(|| {
                FIELD_TEXT
                    .label_filled(&tokens, view.prompt.clone(), dim(palette.ink_muted))
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis)
            }));
        let caret_height = FIELD_TEXT.line();
        let caret = rect()
            .position(
                Position::new_absolute()
                    .top((FIELD_HEIGHT - caret_height) / 2.0)
                    .left(FIELD_LEFT + text_end.min(room)),
            )
            .height(Size::px(caret_height))
            .tw(&tokens, &[w(Dim::Hairline), fill(palette.ink)]);

        let arrow = (!empty).then(|| {
            let on_submit = self.on_submit.clone();
            let key_submit = self.on_submit.clone();
            let enabled = view.enabled;
            let arrow_ring = focusable && arrow_focus() == Focus::Keyboard;
            let disc = rect()
                .a11y_role(AccessibilityRole::Button)
                .a11y_alt(view.submit_label.clone())
                .maybe(focusable, |arrow| {
                    arrow.a11y_id(arrow_id).a11y_focusable(enabled)
                })
                .maybe(!focusable, |arrow| arrow.a11y_focusable(false))
                .position(
                    Position::new_absolute()
                        .top((FIELD_HEIGHT - ARROW) / 2.0)
                        .right(ARROW_INSET),
                )
                .width(Size::px(ARROW))
                .height(Size::px(ARROW))
                .tw(
                    &tokens,
                    &[
                        center(),
                        rounded(Radius::Pill),
                        fill(if pressing() {
                            dim(palette.arrow_pressed)
                        } else {
                            dim(palette.arrow)
                        }),
                    ],
                )
                .child(
                    // The chevron is the button's content item, which Qt stretches over the whole 24 px button
                    // whatever its implicit 12 (`AuthCard.qml:286-290`).
                    symbolic_icon("go-next-symbolic")
                        .edge(ARROW)
                        .colour(dim(palette.ink)),
                )
                .maybe(enabled, |arrow| {
                    arrow
                        .on_pointer_down(move |event: Event<PointerEventData>| {
                            event.stop_propagation();
                            pressing.set(true);
                            press.begin(&event, None);
                        })
                        .on_global_pointer_up(move |_| {
                            press.release();
                            pressing.set_if_modified(false);
                        })
                        .on_press(move |event: Event<PressEventData>| {
                            event.stop_propagation();
                            if press.tap(&event) {
                                on_submit.call(());
                            }
                        })
                        .on_key_down(move |event: Event<KeyboardEventData>| {
                            if focusable && is_activation_key(&event.key) {
                                event.stop_propagation();
                                key_submit.call(());
                            }
                        })
                });
            if arrow_ring {
                outlined_frame(disc, ARROW / 2.0, palette.link_ring, None)
            } else {
                disc
            }
        });

        let surface = outlined_frame(
            rect()
                .width(Size::fill())
                .height(Size::fill())
                .tw(&tokens, &[fill(dim(palette.glass))]),
            FIELD_HEIGHT / 2.0,
            outline,
            None,
        );
        // The wallpaper behind the field, blurred and a little more saturated, under the tint: the part of the screen's picture
        // that lies behind the field, so the whole picture is drawn at the screen's place and the field shows its window on it.
        // The software palette has no blur (`SessionGlass.qml:12-14`).
        let backdrop = view
            .backdrop
            .as_ref()
            .filter(|_| !tokens.reduce_transparency)
            .map(|backdrop| {
                let (x, y) = at();
                rect()
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .width(Size::px(FIELD_WIDTH))
                    .height(Size::px(FIELD_HEIGHT))
                    .tw(&tokens, &[rounded(Radius::Pill), clip()])
                    .child(
                        rect()
                            .position(Position::new_absolute().top(-y).left(-x))
                            .width(Size::px(backdrop.screen.0))
                            .height(Size::px(backdrop.screen.1))
                            .child(
                                ImageViewer::new(backdrop.picture.clone())
                                    .width(Size::fill())
                                    .height(Size::fill())
                                    .aspect_ratio(AspectRatio::Max)
                                    .image_cover(ImageCover::Center)
                                    .blur(FIELD_BLUR)
                                    .saturation(FIELD_SATURATION),
                            ),
                    )
            });
        rect()
            .component("SessionField")
            .a11y_role(AccessibilityRole::PasswordInput)
            .a11y_alt(view.prompt.clone())
            .maybe(focusable, |field| {
                field
                    .a11y_id(a11y_id)
                    .a11y_focusable(true)
                    .on_pointer_down(move |_| a11y_id.request_focus())
            })
            .width(Size::px(FIELD_WIDTH))
            .height(Size::px(FIELD_HEIGHT))
            .on_sized(move |event: Event<SizedEventData>| {
                at.set_if_modified((event.area.min_x(), event.area.min_y()));
            })
            .maybe_child(backdrop)
            // Freya paints a node by its depth in the tree before the order of the source, and the picture sits in nested
            // boxes, so what goes over it is lifted past its depth.
            .child(surface.layer(Layer::Relative(layers::FIELD_FRONT)))
            .child(text_layer.layer(Layer::Relative(layers::FIELD_FRONT)))
            .maybe_child(caret_shown.then(|| caret.layer(Layer::Relative(layers::FIELD_FRONT))))
            .maybe_child(arrow.map(|arrow| arrow.layer(Layer::Relative(layers::FIELD_FRONT))))
    }
}

// ---- The account card --------------------------------------------------------------------------------------------------

/// The shake of a refused field, in px at progress `at` (0 to 1): 0, -8, 8, -4, 0 in four equal steps
/// (`AuthCard.qml:228-255`).
pub fn shake_offset(at: f32) -> f32 {
    const STEPS: [f32; 5] = [0.0, -8.0, 8.0, -4.0, 0.0];
    let scaled = at.clamp(0.0, 1.0) * 4.0;
    let step = (scaled.floor() as usize).min(3);
    let from = STEPS[step];
    let to = STEPS[step + 1];
    from + (to - from) * (scaled - step as f32)
}

/// The status line's opacity at progress `at` of its pulse: 1, 0.4, 1 (`AuthCard.qml:164-180`).
pub fn pulse_opacity(at: f32) -> f32 {
    1.0 - 0.6 * (1.0 - (2.0 * at.clamp(0.0, 1.0) - 1.0).abs())
}

/// The account's picture, its name, the status line, the response field and, after a refusal, "Try again": the card in the
/// lower middle of the lock (`AuthCard.qml`). `width` is what the screen gives it (at most 480).
pub fn session_card(
    view: CardView,
    on_submit: impl Into<EventHandler<()>>,
    on_retry: impl Into<EventHandler<()>>,
) -> SessionCard {
    SessionCard {
        view,
        width: SESSION_CARD_WIDTH,
        on_submit: on_submit.into(),
        on_retry: on_retry.into(),
        busy: None,
        content: None,
        interactive: true,
        show_form: true,
        field_focus: None,
    }
}

/// See [`session_card`].
#[derive(PartialEq)]
pub struct SessionCard {
    view: CardView,
    width: f32,
    on_submit: EventHandler<()>,
    on_retry: EventHandler<()>,
    busy: Option<bool>,
    content: Option<Element>,
    interactive: bool,
    show_form: bool,
    field_focus: Option<FieldFocus>,
}

impl SessionCard {
    /// The card's width: `min(screen - 40, 480)`.
    pub fn width(mut self, width: f32) -> Self {
        self.width = width.min(SESSION_CARD_WIDTH);
        self
    }

    /// Shows the activity ring under the name while the program works (`AuthCard.busy`); `spinning` false keeps it still, as
    /// a hidden screen must not draw a ring for ever (`AuthCard.spinning`).
    pub fn busy(mut self, spinning: bool) -> Self {
        self.busy = Some(spinning);
        self
    }

    /// What sits under the status line: the startup progress, a button (`AuthCard.content`).
    pub fn content(mut self, content: impl Into<Element>) -> Self {
        self.content = Some(content.into());
        self
    }

    /// Whether this card takes input. One that does not shows the picture, the name and what is in its content slot, with no
    /// status line, field or link: the other outputs of a screen with several.
    pub fn interactive(mut self, interactive: bool) -> Self {
        self.interactive = interactive;
        self
    }

    /// Whether the field and the link show (`AuthCard.showForm`): not while a launch shows its progress, and not before the
    /// program has an account.
    pub fn show_form(mut self, show_form: bool) -> Self {
        self.show_form = show_form;
        self
    }

    /// Makes the field a stop of the keyboard focus; see [`SessionField::focusable`].
    pub fn field_focus(mut self, request: u32, on_focus: impl Into<EventHandler<bool>>) -> Self {
        self.field_focus = Some(FieldFocus {
            request,
            on_focus: on_focus.into(),
        });
        self
    }
}

impl Component for SessionCard {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let palette = use_session_palette(&tokens);
        let view = &self.view;
        let quick = DeskMotion::Quick.duration(&tokens);

        // A card that has not shaken yet still runs the animation hook; it just does not move the field.
        let shaken = use_run(u64::from(view.shakes), quick / 2 * 4);
        let shake = if view.shakes == 0 {
            0.0
        } else {
            shake_offset(shaken)
        };
        let pulse = pulse_opacity(use_run(key_of(&view.status), quick * 2));

        let name_shadow = !tokens.reduce_transparency;
        let name = DESK_HEADING
            .label_filled(&tokens, view.name.clone(), palette.ink)
            .max_lines(1)
            .text_overflow(TextOverflow::Ellipsis)
            .text_align(TextAlign::Center)
            .width(Size::fill());
        let status = DESK_SMALL
            .paragraph_filled(
                &tokens,
                view.status.clone(),
                if view.error {
                    palette.danger
                } else {
                    palette.ink_muted
                },
            )
            .text_align(TextAlign::Center)
            .width(Size::fill());

        rect()
            .component("SessionCard")
            .width(Size::px(self.width))
            .tw(&tokens, &[flex_col(), items(Align::Center), gap(S2)])
            .child(session_avatar(view.name.clone(), view.picture.clone()))
            .child(
                rect()
                    .width(Size::fill())
                    .maybe(name_shadow, |label| {
                        label.text_shadow(TextShadow::new(palette.name_shadow, (0.0, 1.0), 3.0))
                    })
                    .a11y_role(AccessibilityRole::Heading)
                    .child(name),
            )
            .maybe_child(self.busy.map(session_spinner))
            .maybe_child(self.interactive.then(|| {
                rect()
                    .width(Size::fill())
                    .tw(&tokens, &[mt(STATUS_PULL)])
                    .opacity(pulse)
                    .a11y_role(AccessibilityRole::Label)
                    .a11y_alt(view.status.clone())
                    .child(status)
            }))
            .maybe_child(
                self.content
                    .clone()
                    .map(|content| rect().width(Size::fill()).child(content)),
            )
            .maybe_child((self.interactive && self.show_form).then(|| {
                let mut field = session_field(view.field.clone(), self.on_submit.clone());
                if let Some(focus) = &self.field_focus {
                    field = field.focusable(focus.request, focus.on_focus.clone());
                }
                rect().tw(&tokens, &[mt(S1)]).offset_x(shake).child(field)
            }))
            .maybe_child(
                (self.interactive && self.show_form && view.retry).then(|| {
                    session_link(crate::tr!("ui-session-try-again"), self.on_retry.clone())
                }),
            )
    }
}

// ---- The activity ring -------------------------------------------------------------------------------------------------

/// The ring's side and stroke (`AuthCard.qml:115-148`), and how long a turn takes.
const SPINNER_SIZE: f32 = 20.0;
const SPINNER_STROKE: f32 = 2.0;
const SPINNER_RADIUS: f32 = 8.0;
const SPINNER_SWEEP: f32 = 260.0;
const SPINNER_TURN_MS: u64 = 900;

/// An arc of `SPINNER_SWEEP` degrees from `start` degrees clockwise from twelve o'clock, as an SVG of the ring's box.
fn ring_arc_svg(start: f32, colour: Color) -> String {
    let at = |degrees: f32| {
        let angle = degrees.to_radians();
        (
            SPINNER_SIZE / 2.0 + SPINNER_RADIUS * angle.sin(),
            SPINNER_SIZE / 2.0 - SPINNER_RADIUS * angle.cos(),
        )
    };
    let (x0, y0) = at(start);
    let (x1, y1) = at(start + SPINNER_SWEEP);
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{size}\" height=\"{size}\" viewBox=\"0 0 {size} {size}\">\
         <path d=\"M {x0:.3} {y0:.3} A {r} {r} 0 1 1 {x1:.3} {y1:.3}\" fill=\"none\" stroke=\"rgb({red},{green},{blue})\" \
         stroke-opacity=\"{alpha}\" stroke-width=\"{stroke}\" stroke-linecap=\"round\"/></svg>",
        size = SPINNER_SIZE,
        r = SPINNER_RADIUS,
        stroke = SPINNER_STROKE,
        red = colour.r(),
        green = colour.g(),
        blue = colour.b(),
        alpha = f32::from(colour.a()) / 255.0,
    )
}

/// The ring that says the program is working (`AuthCard.qml:115-148`): 20 px, a 260 degree arc in the screen's ink that turns once
/// in 900 ms. It stands still when `spinning` is false or motion is reduced.
pub fn session_spinner(spinning: bool) -> SessionSpinner {
    SessionSpinner { spinning }
}

/// See [`session_spinner`].
#[derive(Clone, PartialEq)]
pub struct SessionSpinner {
    spinning: bool,
}

impl Component for SessionSpinner {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let palette = use_session_palette(&tokens);
        let phase = use_cycle_while(SPINNER_TURN_MS, self.spinning && !tokens.reduced_motion);
        // Quantised to a degree, so a turn is not a new picture on every tick of a clock that is faster than the screen.
        let degrees = (phase * 360.0).round();
        let svg = ring_arc_svg(degrees, palette.ink);
        rect()
            .component("SessionSpinner")
            .a11y_role(AccessibilityRole::ProgressIndicator)
            .a11y_alt("Working")
            .width(Size::px(SPINNER_SIZE))
            .height(Size::px(SPINNER_SIZE))
            .child(
                SvgViewer::new((svg.clone(), Bytes::from(svg)))
                    .width(Size::px(SPINNER_SIZE))
                    .height(Size::px(SPINNER_SIZE)),
            )
    }
}

/// The status line sits 2 px closer to the name than the card's gap (`AuthCard.qml:159`).
const STATUS_PULL: Space = Space::new(-2.0, -2.0);

// ---- The background ----------------------------------------------------------------------------------------------------

/// What is behind the lock: the tint, with the user's wallpaper over it when there is one (`BackgroundView.qml`).
pub fn session_background(picture: Option<PathBuf>) -> SessionBackground {
    SessionBackground { picture }
}

/// See [`session_background`].
#[derive(Clone, PartialEq)]
pub struct SessionBackground {
    picture: Option<PathBuf>,
}

impl Component for SessionBackground {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let (top, bottom) = use_session_tint(&tokens);
        let tint = gradient_fill(
            rect().width(Size::fill()).height(Size::fill()),
            LinearGradient::new()
                .angle(0.0)
                .stop(GradientStop::new(top, 0.0))
                .stop(GradientStop::new(bottom, 100.0)),
        );
        rect()
            .component("SessionBackground")
            .width(Size::fill())
            .height(Size::fill())
            .tw(&tokens, &[clip()])
            .child(tint)
            .maybe_child(self.picture.as_ref().map(|path| {
                rect()
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .width(Size::fill())
                    .height(Size::fill())
                    .child(
                        ImageViewer::new(path.clone())
                            .width(Size::fill())
                            .height(Size::fill())
                            .aspect_ratio(AspectRatio::Max)
                            .image_cover(ImageCover::Center),
                    )
            }))
    }
}

/// The size of the screen this component is in, for parts that lie in an overlay whose own size is not the screen's.
#[derive(Clone, Copy)]
struct ScreenSize(State<(f32, f32)>);

/// The size of the [`SessionScreen`] this component is in, in logical px; zero where there is none.
pub(super) fn use_screen_size() -> (f32, f32) {
    use_try_consume::<ScreenSize>().map_or((0.0, 0.0), |state| *state.0.read())
}

/// The picture the screen shows, for the frosted surfaces over it to blur: provided by [`SessionScreen`].
#[derive(Clone, Copy)]
struct BackdropState(State<Option<FieldBackdrop>>);

/// The picture behind the screen this component is in, when it has one and the look is not flat.
pub(super) fn use_backdrop() -> Option<FieldBackdrop> {
    use_try_consume::<BackdropState>().and_then(|state| state.0.read().clone())
}

/// The tint and the picture of a screen, and the way each gives way to the next: the old picture stays under the new one while
/// that fades in, and the tint's two colours move to the new pair (`BackgroundView.qml:44-146`). With a fade of 0 ms the new
/// one is there at once.
#[derive(PartialEq)]
struct SessionWallpaper {
    picture: Option<PathBuf>,
    size: (f32, f32),
    zoom: f32,
    scrim: f32,
    tint: (Color, Color),
    fade_ms: u64,
}

impl Component for SessionWallpaper {
    fn render(&self) -> impl IntoElement {
        let (width, height) = self.size;
        // What shows under the picture that is fading in, and the tint it is moving from: the last that was fully there.
        let mut under = use_state(|| None::<PathBuf>);
        let mut tint_from = use_state(|| self.tint);
        let picture_key = key_of(&format!("{:?}", self.picture));
        let progress = use_run(picture_key, self.fade_ms);
        let tint_key = key_of(&format!("{:?}", self.tint));
        let tint_progress = use_run(tint_key, self.fade_ms);
        use_side_effect_with_deps(
            &(self.picture.clone(), progress >= 1.0),
            move |(picture, done): &(Option<PathBuf>, bool)| {
                if *done {
                    under.set_if_modified(picture.clone());
                }
            },
        );
        use_side_effect_with_deps(
            &(self.tint, tint_progress >= 1.0),
            move |&(tint, done): &((Color, Color), bool)| {
                if done {
                    tint_from.set_if_modified(tint);
                }
            },
        );
        let (from_top, from_bottom) = tint_from();
        let top = mix_colour(from_top, self.tint.0, tint_progress);
        let bottom = mix_colour(from_bottom, self.tint.1, tint_progress);
        let tint = gradient_fill(
            rect().width(Size::fill()).height(Size::fill()),
            LinearGradient::new()
                .angle(0.0)
                .stop(GradientStop::new(top, 0.0))
                .stop(GradientStop::new(bottom, 100.0)),
        );
        let image = |path: &PathBuf, opacity: f32| {
            rect()
                .position(Position::new_absolute().top(0.0).left(0.0))
                .width(Size::px(width))
                .height(Size::px(height))
                .opacity(opacity)
                .child(
                    ImageViewer::new(path.clone())
                        .width(Size::px(width))
                        .height(Size::px(height))
                        .aspect_ratio(AspectRatio::Max)
                        .image_cover(ImageCover::Center),
                )
        };
        let fading = progress < 1.0;
        let beneath = if fading {
            under.read().clone().map(|path| {
                image(
                    &path,
                    if self.picture.is_some() {
                        1.0
                    } else {
                        1.0 - progress
                    },
                )
            })
        } else {
            None
        };
        let above = self
            .picture
            .as_ref()
            .map(|path| image(path, if fading { progress } else { 1.0 }));
        let shown = self.picture.is_some() || (fading && beneath.is_some());
        rect()
            .width(Size::fill())
            .height(Size::fill())
            .child(tint)
            .child(
                rect()
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .width(Size::px(width))
                    .height(Size::px(height))
                    .scale(self.zoom)
                    .maybe_child(beneath)
                    .maybe_child(above),
            )
            .maybe_child(shown.then(|| {
                rect()
                    .layer(Layer::Relative(layers::LOCK_SCRIM))
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .width(Size::px(width))
                    .height(Size::px(height))
                    .opacity(self.scrim)
                    .child(session_scrim())
            }))
    }
}

/// The scrim over a wallpaper that keeps the clock and the field readable (`BackgroundView.qml:226-249`): black at 0.22 at the
/// top, 0.04 in the middle, 0.42 at the bottom.
pub fn session_scrim() -> SessionScrim {
    SessionScrim
}

/// See [`session_scrim`].
#[derive(Clone, PartialEq)]
pub struct SessionScrim;

impl Component for SessionScrim {
    fn render(&self) -> impl IntoElement {
        let [top, middle, bottom] = SessionPalette::scrim();
        gradient_fill(
            rect()
                .component("SessionScrim")
                .width(Size::fill())
                .height(Size::fill()),
            LinearGradient::new()
                .angle(0.0)
                .stop(GradientStop::new(top, 0.0))
                .stop(GradientStop::new(middle, 50.0))
                .stop(GradientStop::new(bottom, 100.0)),
        )
    }
}

// ---- The screen ----------------------------------------------------------------------------------------------------

/// What the whole lock screen shows (`AuthScreen.qml`).
#[derive(Clone, Debug, PartialEq)]
pub struct ScreenView {
    /// The account card.
    pub card: CardView,
    /// The date and time.
    pub clock: ClockFace,
    /// The user's wallpaper; the tint shows without one.
    pub wallpaper: Option<PathBuf>,
    /// The credentials were accepted and the controls fade out (`leaving`).
    pub leaving: bool,
}

/// The whole lock screen of one output: the background, the clock near the top, the card near the bottom, and the host's bar
/// and overlay on top (`AuthScreen.qml`). It plays the entrance when it first draws and the exit when `leaving` turns on,
/// repainting them: the clock and the card slide and fade, the card shrinks as it goes, the picture settles and then pushes in,
/// and the scrim fades (`AuthScreen.qml:251-387`).
pub fn session_screen(
    view: ScreenView,
    on_submit: impl Into<EventHandler<()>>,
    on_retry: impl Into<EventHandler<()>>,
) -> SessionScreen {
    SessionScreen {
        view,
        top: None,
        overlay: None,
        on_submit: on_submit.into(),
        on_retry: on_retry.into(),
        dimmed: false,
        crossfade: false,
        interactive: true,
        busy: None,
        show_form: true,
        content: None,
        corner_leading: Vec::new(),
        corner_trailing: Vec::new(),
        gesture: None,
        field_focus: None,
    }
}

/// See [`session_screen`].
#[derive(PartialEq)]
pub struct SessionScreen {
    view: ScreenView,
    top: Option<Element>,
    overlay: Option<Element>,
    on_submit: EventHandler<()>,
    on_retry: EventHandler<()>,
    dimmed: bool,
    crossfade: bool,
    interactive: bool,
    busy: Option<bool>,
    show_form: bool,
    content: Option<Element>,
    corner_leading: Vec<Element>,
    corner_trailing: Vec<Element>,
    gesture: Option<Element>,
    field_focus: Option<FieldFocus>,
}

impl SessionScreen {
    /// Fades the clock and the card back (to 0.25 and 0.15) while a panel is open over them (`AuthScreen.dimmed`).
    pub fn dimmed(mut self, dimmed: bool) -> Self {
        self.dimmed = dimmed;
        self
    }

    /// Cross-fades from one wallpaper, and from one tint, to the next over 320 ms (`AuthScreen.crossfade`). The lock has one
    /// picture for its whole life and appears without a fade.
    pub fn crossfade(mut self, crossfade: bool) -> Self {
        self.crossfade = crossfade;
        self
    }

    /// Whether this output takes input. One that does not shows the picture, the clock, the avatar and the name, and no
    /// status line, field or corner (`AuthScreen.interactive`).
    pub fn interactive(mut self, interactive: bool) -> Self {
        self.interactive = interactive;
        self
    }

    /// The activity ring under the name; see [`SessionCard::busy`].
    pub fn busy(mut self, spinning: bool) -> Self {
        self.busy = Some(spinning);
        self
    }

    /// Whether the field and the link show; see [`SessionCard::show_form`].
    pub fn show_form(mut self, show_form: bool) -> Self {
        self.show_form = show_form;
        self
    }

    /// What goes in the card under the status line (`AuthScreen.cardContent`).
    pub fn card_content(mut self, content: impl Into<Element>) -> Self {
        self.content = Some(content.into());
        self
    }

    /// The row of controls in the bottom left corner, 20 px from the edges, 4 px apart (`AuthScreen.cornerLeadingContent`).
    pub fn corner_leading(mut self, controls: Vec<Element>) -> Self {
        self.corner_leading = controls;
        self
    }

    /// The row of controls in the bottom right corner (`AuthScreen.cornerContent`).
    pub fn corner_trailing(mut self, controls: Vec<Element>) -> Self {
        self.corner_trailing = controls;
        self
    }

    /// An area along the bottom edge that takes a gesture. It is drawn under the corner rows, so what it does not cover with
    /// its own controls leaves a press on a corner button to the button.
    pub fn gesture(mut self, area: impl Into<Element>) -> Self {
        self.gesture = Some(area.into());
        self
    }

    /// Makes the field a stop of the keyboard focus; see [`SessionField::focusable`].
    pub fn field_focus(mut self, request: u32, on_focus: impl Into<EventHandler<bool>>) -> Self {
        self.field_focus = Some(FieldFocus {
            request,
            on_focus: on_focus.into(),
        });
        self
    }

    /// The bar across the top (z 20). It fades with the other controls.
    pub fn top(mut self, bar: impl Into<Element>) -> Self {
        self.top = Some(bar.into());
        self
    }

    /// What goes over everything (z 25): the volume card. It does not fade.
    pub fn overlay(mut self, overlay: impl Into<Element>) -> Self {
        self.overlay = Some(overlay.into());
        self
    }
}

impl Component for SessionScreen {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        // The screen is as large as the surface it is in, whatever the compositor made it, and follows it when it changes.
        let mut size = use_state(|| (0.0_f32, 0.0_f32));
        use_provide_context(|| ScreenSize(size));
        let (width, height) = size();
        let leaving = self.view.leaving;
        let enter = DeskMotion::SessionEnter.duration(&tokens);
        let exit = DeskMotion::SessionExit.duration(&tokens);

        // `Component.onCompleted` sets `entered` after the first frame (`SessionScreen.qml:149-153`).
        let mut entered = use_state(|| false);
        use_side_effect(move || {
            if !*entered.peek() {
                entered.set(true);
            }
        });
        let entered = entered();
        let showing = entered && !leaving;
        let motion = if leaving { exit } else { enter };
        let fade = use_tween_with(
            0.0,
            if showing { 1.0 } else { 0.0 },
            motion,
            Function::Linear,
        );
        // The clock and the card go back behind a panel (`AuthScreen.qml:126, 166`).
        let clock_fade = use_tween_with(
            0.0,
            match (showing, self.dimmed) {
                (false, _) => 0.0,
                (true, true) => 0.25,
                (true, false) => 1.0,
            },
            motion,
            Function::Linear,
        );
        let card_fade = use_tween_with(
            0.0,
            match (showing, self.dimmed) {
                (false, _) => 0.0,
                (true, true) => 0.15,
                (true, false) => 1.0,
            },
            motion,
            Function::Linear,
        );
        let clock_shift = use_tween_with(
            24.0,
            if leaving {
                -16.0
            } else if entered {
                0.0
            } else {
                24.0
            },
            motion,
            Function::Cubic,
        );
        let card_shift = use_tween_with(
            28.0,
            if entered { 0.0 } else { 28.0 },
            enter,
            Function::Cubic,
        );
        let card_scale = use_tween_eased(
            1.0,
            if leaving { 0.96 } else { 1.0 },
            exit,
            Function::Cubic,
            Ease::In,
        );
        let zoom = use_tween_with(
            1.03,
            if leaving {
                1.04
            } else if entered {
                1.0
            } else {
                1.03
            },
            if leaving { exit } else { enter * 2 },
            Function::Cubic,
        );
        let scrim = use_tween_with(1.0, if leaving { 0.0 } else { 1.0 }, exit, Function::Linear);

        let tint = use_session_tint(&tokens);
        // What frosted surfaces over this screen blur: the picture, placed as the screen draws it.
        let backdrop_now = self
            .view
            .wallpaper
            .clone()
            .filter(|_| !tokens.reduce_transparency)
            .map(|picture| FieldBackdrop {
                picture,
                screen: (width, height),
            });
        let backdrop = use_hook(|| State::create(backdrop_now.clone()));
        use_provide_context(|| BackdropState(backdrop));
        use_side_effect_with_deps(&backdrop_now, move |now: &Option<FieldBackdrop>| {
            let mut backdrop = backdrop;
            backdrop.set_if_modified(now.clone());
        });
        let background = rect()
            .position(Position::new_absolute().top(0.0).left(0.0))
            .width(Size::px(width))
            .height(Size::px(height))
            .tw(&tokens, &[clip()])
            .child(SessionWallpaper {
                picture: self.view.wallpaper.clone(),
                size: (width, height),
                zoom,
                scrim,
                tint,
                fade_ms: if self.crossfade {
                    DeskMotion::SessionFade.duration(&tokens)
                } else {
                    0
                },
            });

        let clock_top = (height * 0.08).round();
        let clock = rect()
            .layer(Layer::Relative(layers::LOCK_CONTENT))
            .position(Position::new_absolute().top(clock_top).left(0.0))
            .width(Size::px(width))
            .tw(&tokens, &[flex_col(), items(Align::Center)])
            .opacity(clock_fade)
            .offset_y(clock_shift)
            .child(session_clock(self.view.clock.clone()));

        let mut card_view = self.view.card.clone();
        card_view.field.backdrop = self.view.wallpaper.clone().map(|picture| FieldBackdrop {
            picture,
            screen: (width, height),
        });
        let card_width = (width - 40.0).min(SESSION_CARD_WIDTH);
        let card = rect()
            .layer(Layer::Relative(layers::LOCK_CONTENT))
            .position(
                Position::new_absolute()
                    .bottom((height * 0.10).round())
                    .left(((width - card_width) / 2.0).max(0.0)),
            )
            .opacity(card_fade)
            .offset_y(card_shift)
            .scale(card_scale)
            .child({
                let mut card =
                    session_card(card_view, self.on_submit.clone(), self.on_retry.clone())
                        .width(card_width)
                        .interactive(self.interactive)
                        .show_form(self.show_form);
                if let Some(spinning) = self.busy {
                    card = card.busy(spinning);
                }
                if let Some(content) = &self.content {
                    card = card.content(content.clone());
                }
                if let Some(focus) = &self.field_focus {
                    card = card.field_focus(focus.request, focus.on_focus.clone());
                }
                card
            });

        // The rows of controls in the corners: 20 px in, 4 px apart, fading in with the other controls.
        let corner = |controls: &Vec<Element>, trailing: bool| {
            (self.interactive && !controls.is_empty()).then(|| {
                let place = Position::new_absolute().bottom(20.0);
                rect()
                    .layer(Layer::Relative(layers::LOCK_CONTENT))
                    .position(if trailing {
                        place.right(20.0)
                    } else {
                        place.left(20.0)
                    })
                    .opacity(fade)
                    .tw(&tokens, &[flex_row(), items(Align::Center), gap(S1)])
                    .children(controls.clone())
            })
        };

        rect()
            .component("SessionScreen")
            .width(Size::fill())
            .height(Size::fill())
            .tw(&tokens, &[clip()])
            .on_sized(move |event: Event<SizedEventData>| {
                size.set_if_modified((event.area.width(), event.area.height()));
            })
            .child(background)
            .child(clock)
            .child(card)
            .maybe_child(
                self.gesture
                    .clone()
                    .filter(|_| self.interactive)
                    .map(|area| {
                        rect()
                            .layer(Layer::Relative(layers::LOCK_CONTENT))
                            .position(Position::new_absolute().bottom(0.0).left(0.0))
                            .width(Size::px(width))
                            .child(area)
                    }),
            )
            .maybe_child(corner(&self.corner_leading, false))
            .maybe_child(corner(&self.corner_trailing, true))
            .maybe_child(self.top.clone().map(|bar| {
                rect()
                    .layer(Layer::Relative(layers::LOCK_BAR))
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .width(Size::px(width))
                    .opacity(fade)
                    .child(bar)
            }))
            .maybe_child(self.overlay.clone().map(|overlay| {
                rect()
                    .layer(Layer::Relative(layers::LOCK_OVERLAY))
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .width(Size::px(width))
                    .height(Size::px(height))
                    .child(overlay)
            }))
    }
}

// ---- The bar ------------------------------------------------------------------------------------------------------------

/// What the lock's bar shows (`StatusBar.qml` in the locked context).
#[derive(Clone, Debug, PartialEq)]
pub struct BarView {
    /// `ddd d MMM`, the first label of the clock pill.
    pub date: String,
    /// The time, `hh:mm`, the second label.
    pub time: String,
    /// The system monitor pill's readouts, while the status daemon's feed is fresh: the pill is absent otherwise, not a row of
    /// dashes (`StatusBar.qml:190-197`).
    pub metrics: Option<Vec<MetricReadout>>,
    /// The keyboard layouts the compositor reports, when it does: the selector shows only then (`StatusBar.qml:205`).
    pub keyboard: Option<LayoutView>,
    /// The symbolic icons of the controls cluster: network, volume, Bluetooth.
    pub indicators: Vec<String>,
}

/// The lock screen's top bar: the same bar as the desktop's with only what a locked session may use
/// (`DesktopLayout.js`): the search button disabled and dimmed, the clock pill, the keyboard layout selector, the controls
/// cluster and the notification bell. Only the selector does anything: `SessionScreen.qml:125-140` connects none of the other
/// controls' signals.
pub fn session_bar(view: BarView) -> SessionBar {
    SessionBar {
        view,
        on_layout: EventHandler::new(|_: usize| {}),
        on_layout_menu: EventHandler::new(|_: bool| {}),
    }
}

/// See [`session_bar`].
#[derive(Clone, PartialEq)]
pub struct SessionBar {
    view: BarView,
    on_layout: EventHandler<usize>,
    on_layout_menu: EventHandler<bool>,
}

impl SessionBar {
    /// Runs `on_layout` with the index of the layout the person chose in the selector's menu.
    pub fn on_layout(mut self, on_layout: impl Into<EventHandler<usize>>) -> Self {
        self.on_layout = on_layout.into();
        self
    }

    /// Runs `on_menu` when the selector's menu opens (`true`) and when it has gone (`false`), so the program can leave the
    /// keys to the menu while it is up.
    pub fn on_layout_menu(mut self, on_menu: impl Into<EventHandler<bool>>) -> Self {
        self.on_layout_menu = on_menu.into();
        self
    }
}

/// One keyboard layout the compositor offers (an input source of `bingux-statusd`'s records).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutChoice {
    /// What the bar shows, `shortName` or the id when there is none, cut to 12 characters (`InputSourceSelector.qml:26-31`).
    pub short: String,
    /// What the menu and the pill's name say (`displayName`).
    pub name: String,
}

/// What the keyboard layout selector of the bar shows (`InputSourceSelector.qml`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutView {
    /// Every layout on offer.
    pub choices: Vec<LayoutChoice>,
    /// The one in use.
    pub current: Option<usize>,
    /// A change is under way: the selector takes no press until it is done (`selectionBusy`).
    pub busy: bool,
    /// Why the last change failed; the menu opens again with the words under its rows (`lastError`).
    pub error: Option<String>,
    /// The layout Super+Space has cycled to while the key is held: the menu is up with its row lit, and a release closes it.
    pub cycling: Option<usize>,
}

/// The selector's pill and, from it, the menu of layouts (`InputSourceSelector.qml`): 32 px high and as wide as its widest
/// label plus 16 px each side so that it does not change width with the layout, a semibold label centred in a bar control's
/// face, the elevated face while its menu is open. A press opens the card 260 px wide under it, right edges together, with the
/// heading "Keyboard layout" over a row for each layout and a tick on the one in use; a row chooses it.
pub fn session_layout_pill(
    view: LayoutView,
    on_select: impl Into<EventHandler<usize>>,
    on_menu: impl Into<EventHandler<bool>>,
) -> SessionLayoutPill {
    SessionLayoutPill {
        view,
        on_select: on_select.into(),
        on_menu: on_menu.into(),
    }
}

/// See [`session_layout_pill`].
#[derive(Clone, PartialEq)]
pub struct SessionLayoutPill {
    view: LayoutView,
    on_select: EventHandler<usize>,
    on_menu: EventHandler<bool>,
}

/// The room each side of the content of the clock and of the cluster (`Theme.barPrimaryPadding`).
const BAR_PRIMARY_PAD: Space = Space::new(16.0, 16.0);
/// The gap between the controls of the bar's right zone (`Theme.barControlGap`).
const BAR_CONTROL_GAP: Space = Space::new(2.0, 2.0);
/// The room a menu's text row adds to its line: 4 px above and below (`InputSourceSelector.qml`).
const MENU_ROW_PAD: f32 = 8.0;
/// The lines the error under the rows may take.
const ERROR_LINES: usize = 3;
/// The menu's width (`InputSourceSelector.qml`, `popupWidth`).
const LAYOUT_MENU_WIDTH: f32 = 260.0;
/// The room each side of the label in the selector (`Theme.barPrimaryPadding`).
const LAYOUT_PAD: f32 = 16.0;
/// The menu of `view`: the heading, a row for each layout, the error when there is one.
fn layout_menu(view: &LayoutView, on_select: &EventHandler<usize>, lit: usize) -> DeskMenu {
    // Called while the pill renders: the rows hold event handlers, which need the render's scope, so a press or an effect
    // cannot build them.
    let tokens = tokens_now();
    let palette = SessionPalette::lock(&tokens);
    let line = DESK_CAPTION.line();
    let mut rows = vec![desk_menu_content(
        rect().tw(&tokens, &[py(S1), px(S2)]).child(
            DESK_CAPTION
                .label(&tokens, crate::tr!("ui-session-layout-heading"))
                .max_lines(1),
        ),
        line + MENU_ROW_PAD,
    )];
    for (index, choice) in view.choices.iter().enumerate() {
        let on_select = on_select.clone();
        rows.push(
            desk_menu_item(choice.name.clone(), move |()| on_select.call(index))
                .checked(view.current == Some(index)),
        );
    }
    if let Some(error) = &view.error {
        rows.push(desk_menu_content(
            rect().tw(&tokens, &[py(S1), px(S2)]).child(
                DESK_CAPTION
                    .label_filled(&tokens, error.clone(), palette.layout_warning)
                    .max_lines(ERROR_LINES),
            ),
            ERROR_LINES as f32 * line + MENU_ROW_PAD,
        ));
    }
    let menu = desk_menu(rows)
        .compact()
        .fixed_width(LAYOUT_MENU_WIDTH)
        .name(crate::tr!("ui-session-layout-heading"));
    // The row of `lit` is lit from the start: the heading is the first row.
    if view.choices.is_empty() {
        menu
    } else {
        menu.choice(lit.min(view.choices.len() - 1) + 1)
    }
}

impl Component for SessionLayoutPill {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let overlays = use_overlays();
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let mut area = use_state(Area::default);
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let press = use_press();
        let view = &self.view;
        let enabled = !view.choices.is_empty() && !view.busy;
        let open = overlays.desk_menu_open();

        let on_menu = self.on_menu.clone();
        use_side_effect_with_deps(&open, move |&open: &bool| on_menu.call(open));

        // The menu is built here, in the render, and the press and the reopening only show it.
        let lit = view.cycling.or(view.current).unwrap_or(0);
        let menu = layout_menu(view, &self.on_select, lit);

        // Super+Space held cycles the layouts with the menu up and the row of the layout it has reached lit; letting go closes it
        // (`InputSourceSelector.qml`, `cycleSource` and `finishCycle`).
        let mut cycled = use_state(|| false);
        let cycling = menu.clone();
        use_side_effect_with_deps(
            &(view.cycling, view.current),
            move |&(step, _): &(Option<usize>, Option<usize>)| {
                if step.is_some() {
                    overlays.show_desk_menu(
                        DeskMenuAt::Below(AnchorRect::of(&area.peek())),
                        cycling.clone(),
                    );
                    cycled.set(true);
                } else if *cycled.peek() {
                    cycled.set(false);
                    overlays.close_desk_menu();
                }
            },
        );

        // A change that failed keeps the menu up with the reason (`InputSourceSelector.qml:117-120`): the card opens again with
        // it.
        let reopen = menu.clone();
        use_side_effect_with_deps(&view.error, move |error: &Option<String>| {
            if error.is_some() {
                overlays.show_desk_menu(
                    DeskMenuAt::Below(AnchorRect::of(&area.peek())),
                    reopen.clone(),
                );
            }
        });

        let toggle = {
            let menu = menu.clone();
            move || {
                if overlays.desk_menu_open() {
                    overlays.close_desk_menu();
                } else if enabled {
                    overlays.show_desk_menu(
                        DeskMenuAt::Below(AnchorRect::of(&area.peek())),
                        menu.clone(),
                    );
                }
            }
        };
        let on_key = toggle.clone();

        // The bubble comes after 500 ms of rest, or at once soon after another (`BarTooltip.qml`), and not while the menu is up.
        let tip_wanted = enabled && hovering() && !open;
        let tip_name = view
            .current
            .and_then(|index| view.choices.get(index))
            .map_or_else(
                || crate::tr!("ui-session-layout-unavailable"),
                |choice| choice.name.clone(),
            );
        let mut tip_task = use_state(|| None::<TaskHandle>);
        use_side_effect_with_deps(&tip_wanted, move |&wanted: &bool| {
            if let Some(task) = tip_task.write().take() {
                task.cancel();
            }
            if !wanted {
                overlays.hide_desk_tip();
                return;
            }
            let bubble =
                tooltip_bubble(tip_name.clone()).supporting(crate::tr!("ui-session-layout-hint"));
            let task = spawn(async move {
                if !overlays.desk_tip_warm() {
                    timer(Duration::from_millis(Desk::TOOLTIP_DELAY_MS)).await;
                }
                overlays.show_desk_tip(AnchorRect::of(&area.peek()), bubble);
            });
            tip_task.set(Some(task));
        });

        let widest = view
            .choices
            .iter()
            .map(|choice| text_width(&choice.short, DESK_TEXT_STRONG))
            .fold(text_width("--", DESK_TEXT_STRONG), f32::max)
            .ceil();
        // The pill's name for assistive technology (`Accessible.name`).
        let name = match view.current.and_then(|index| view.choices.get(index)) {
            Some(choice) => crate::tr!("ui-session-layout-pill", name = choice.name.as_str()),
            None => crate::tr!("ui-session-layout-pill-none"),
        };
        let state = BarState {
            hovered: enabled && hovering(),
            pressed: enabled && pressing(),
            selected: open,
            focused: enabled && focus() == Focus::Keyboard,
        };
        // The label is muted while the compositor offers nothing (`InputSourceSelector.qml:228`).
        let ink = if view.choices.is_empty() {
            DeskPaint::Muted
        } else {
            DeskPaint::Text
        };
        let labels: Vec<String> = view
            .choices
            .iter()
            .map(|choice| choice.short.clone())
            .collect();
        // The label rolls to the new layout's name as the count of `AnimatedCount.qml` does, straight to it however far it is
        // (`stepValues: false`).
        let label = rect()
            .width(Size::px(widest))
            .tw(&tokens, &[center()])
            .child(
                animated_count(view.current.unwrap_or(0) as i64)
                    .style(DESK_TEXT_STRONG)
                    .labels(labels)
                    .step_values(false)
                    .colour(ink.color(&tokens)),
            );
        let face = bar_control_surface(state, label)
            .fill_width()
            .face_padding(Space::new(LAYOUT_PAD - 3.0, LAYOUT_PAD - 3.0))
            .focus(focus());
        rect()
            .component("SessionLayoutPill")
            .width(Size::px(widest + LAYOUT_PAD + LAYOUT_PAD))
            .a11y_id(a11y_id)
            .a11y_focusable(enabled)
            .a11y_enabled(enabled)
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(name)
            .on_sized(move |event: Event<SizedEventData>| area.set_if_modified(event.area))
            .maybe(enabled, |pill| {
                pill.on_pointer_enter(move |_| hovering.set(true))
                    .on_pointer_leave(move |_| {
                        hovering.set(false);
                        pressing.set_if_modified(false);
                    })
                    .on_pointer_down(move |event: Event<PointerEventData>| {
                        event.stop_propagation();
                        pressing.set(true);
                        press.begin(&event, None);
                    })
                    .on_global_pointer_move(move |event: Event<PointerEventData>| {
                        press.moved(&event);
                    })
                    .on_global_pointer_up(move |_| {
                        press.release();
                        pressing.set_if_modified(false);
                    })
                    .on_press(move |event: Event<PressEventData>| {
                        event.stop_propagation();
                        if press.tap(&event) {
                            toggle();
                            a11y_id.request_focus();
                        }
                    })
                    .on_key_down(move |event: Event<KeyboardEventData>| {
                        if is_activation_key(&event.key) {
                            event.stop_propagation();
                            on_key();
                        }
                    })
            })
            .child(face)
    }
}

impl Component for SessionBar {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let view = &self.view;
        let label = |text: &str| {
            DESK_TEXT_STRONG
                .label(&tokens, text.to_owned())
                .max_lines(1)
        };
        // The clock and the cluster are as wide as their content and 16 px each side (`Theme.barPrimaryPadding`), and answer the
        // pointer with the hover and press layers although a press does nothing (`StatusBar.qml:124-135,215-225`).
        let clock = pill([
            label(&view.date).into_element(),
            label(&view.time).into_element(),
        ])
        .horizontal_padding(BAR_PRIMARY_PAD)
        .interactive();
        // The pill answers the pointer and the keyboard although a press does nothing here: `SessionScreen.qml:125-140` connects
        // neither `metricsPerformanceRequested` nor `metricsConfigureRequested`.
        let metrics = view.metrics.as_ref().map(|readouts| {
            pill([metric_readouts(readouts)])
                .horizontal_padding(BAR_PRIMARY_PAD)
                .item_gap(space::PAD)
                .on_press(crate::tr!("ui-session-bar-metrics"), |()| {})
                .into_element()
        });
        let keyboard = view.keyboard.clone().map(|layouts| {
            session_layout_pill(layouts, self.on_layout.clone(), self.on_layout_menu.clone())
                .into_element()
        });
        let controls = (!view.indicators.is_empty()).then(|| {
            pill(view.indicators.iter().map(|name| {
                symbolic_icon(name.clone())
                    .size(IconSize::Control)
                    .paint(Paint::Desk(DeskPaint::Text))
                    .into_element()
            }))
            .horizontal_padding(BAR_PRIMARY_PAD)
            .interactive()
        });
        let bell = desk_icon_button(
            "preferences-system-notifications-symbolic",
            crate::tr!("ui-session-bar-notifications"),
            |()| {},
        )
        .bar();
        let search = rect().opacity(0.4).child(
            desk_icon_button(
                "system-search-symbolic",
                crate::tr!("ui-session-bar-search"),
                |()| {},
            )
            .bar()
            .enabled(false),
        );
        let zone = |align: Align| {
            rect().tw(
                &tokens,
                &[
                    w_flex(),
                    h_full(),
                    flex_row(),
                    items(Align::Center),
                    justify(align),
                    gap(BAR_CONTROL_GAP),
                ],
            )
        };
        rect()
            .component("SessionBar")
            .tw(
                &tokens,
                &[
                    w_full(),
                    h(Dim::Box8),
                    flex_row(),
                    grow_children(),
                    bg(Paint::Desk(DeskPaint::Bar)),
                ],
            )
            .child(zone(Align::Start).child(search))
            .child(clock)
            .child(
                zone(Align::End)
                    .maybe_child(metrics)
                    .maybe_child(keyboard)
                    .maybe_child(controls)
                    .child(bell),
            )
            .child(
                rect()
                    .position(Position::new_absolute().bottom(0.0).left(0.0))
                    .tw(
                        &tokens,
                        &[
                            w_full(),
                            h(Dim::Hairline),
                            bg(Paint::Desk(DeskPaint::BarDivider)),
                        ],
                    ),
            )
    }
}

// ---- The volume card -------------------------------------------------------------------------------------------------

/// The OSD card of the lock (`SessionOsd.qml`): centred on the output in the lock's palette. It fades and scales in when a
/// reading arrives while it is hidden, and fades out when the reading goes, keeping what it showed until it has gone
/// (`OsdCard.qml:58-93`). `None` is no card.
pub fn session_osd(reading: Option<OsdReading>) -> SessionOsd {
    SessionOsd { reading }
}

/// See [`session_osd`].
#[derive(Clone, PartialEq)]
pub struct SessionOsd {
    reading: Option<OsdReading>,
}

impl Component for SessionOsd {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        // What the card last showed, so that it keeps its words while it fades out.
        let last = use_hook(|| std::rc::Rc::new(std::cell::RefCell::new(None::<OsdReading>)));
        if let Some(reading) = &self.reading {
            *last.borrow_mut() = Some(reading.clone());
        }
        let shown = self.reading.is_some();
        let open = DeskMotion::PopupOpen.duration(&tokens);
        let close = DeskMotion::OsdClose.duration(&tokens);
        let fade = use_tween_with(
            0.0,
            if shown { 1.0 } else { 0.0 },
            if shown { open } else { close },
            Function::Cubic,
        );
        // The scale starts from 0.9 only when the card was gone; a card that is still fading out comes back at full size.
        let scale = use_tween_with(
            Desk::POPUP_INITIAL_SCALE,
            if shown || fade > 0.001 {
                1.0
            } else {
                Desk::POPUP_INITIAL_SCALE
            },
            if shown && fade < 0.001 { open } else { 0 },
            Function::Cubic,
        );
        let held = last.borrow().clone();
        let card = held.map(|reading| {
            osd_card(reading)
                .palette(crate::style::desktop::OsdPalette::session())
                .draw(ChromeDraw::Tree)
        });
        rect()
            .component("SessionOsd")
            .width(Size::fill())
            .height(Size::fill())
            .tw(&tokens, &[center()])
            .maybe_child(card.map(|card| {
                rect()
                    .opacity(fade)
                    .scale(scale)
                    .a11y_role(AccessibilityRole::Status)
                    .child(card)
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_are_the_first_letters_of_the_first_and_last_word() {
        assert_eq!(initials("Ada Lovelace"), "AL");
        assert_eq!(initials("ada"), "A");
        assert_eq!(initials("  ada   king  lovelace "), "AL");
        assert_eq!(initials(""), "");
        assert_eq!(initials("élan vital"), "ÉV");
    }

    #[test]
    fn the_shake_goes_left_right_left_and_home() {
        assert_eq!(shake_offset(0.0), 0.0);
        assert_eq!(shake_offset(0.25), -8.0);
        assert_eq!(shake_offset(0.5), 8.0);
        assert_eq!(shake_offset(0.75), -4.0);
        assert_eq!(shake_offset(1.0), 0.0);
        assert_eq!(shake_offset(0.125), -4.0);
    }

    #[test]
    fn the_pulse_dips_to_four_tenths_and_comes_back() {
        assert_eq!(pulse_opacity(0.0), 1.0);
        assert!((pulse_opacity(0.5) - 0.4).abs() < 1e-6);
        assert_eq!(pulse_opacity(1.0), 1.0);
    }
}
