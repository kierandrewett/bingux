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
use super::symbolic::symbolic_icon;
use super::tooltip::{AnchorRect, tooltip_bubble};
use crate::component::ComponentName;
use crate::controls::path_label::text_width;
use crate::controls::press::use_press;
use crate::motion::{use_cycle, use_tween_eased, use_tween_with};
use crate::shell::overlays::use_overlays;
use crate::style::desktop::{SessionPalette, outlined_frame};
use crate::style::*;
use crate::surface::{is_activation_key, tokens_now, use_enabled, use_tokens};
use crate::typography::{Ink, TextStyle};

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
fn key_of(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// Progress from 0 to 1 over `ms`, starting again when `key` changes. 1 when `ms` is 0.
fn use_run(key: u64, ms: u64) -> f32 {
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

fn lerp(from: Color, to: Color, at: f32) -> Color {
    let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * at).round() as u8;
    Color::from_argb(
        mix(from.a(), to.a()),
        mix(from.r(), to.r()),
        mix(from.g(), to.g()),
        mix(from.b(), to.b()),
    )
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

/// The time's style (`AuthClock.qml:350-353`): 120 px Light, letters 3 px closer, a line 0.85 of the font's own height.
pub const CLOCK_TIME: TextStyle = TextStyle {
    size: TextSize::Clock,
    weight: FontWeight::LIGHT,
    ink: Ink::Desk(DeskPaint::Text),
    leading: 1.21 * 0.85,
    tracking: -3.0,
    tabular: false,
    mono: false,
};
const CLOCK_DATE: TextStyle = TextStyle {
    size: TextSize::Lead,
    weight: FontWeight::SEMI_BOLD,
    ink: Ink::Desk(DeskPaint::Text),
    leading: 1.21,
    tracking: 0.0,
    tabular: false,
    mono: false,
};
const CLOCK_PERIOD: TextStyle = TextStyle {
    size: TextSize::ClockPeriod,
    weight: FontWeight::SEMI_BOLD,
    ink: Ink::Desk(DeskPaint::Text),
    leading: 1.21,
    tracking: 0.0,
    tabular: false,
    mono: false,
};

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
        let palette = SessionPalette::lock(&tokens);
        let face = &self.face;
        let shadowed = !tokens.reduce_transparency;
        let date = CLOCK_DATE
            .label_filled(&tokens, face.date.clone(), palette.ink.with_af32(0.9))
            .max_lines(1);
        let time_width = text_width(&face.time, CLOCK_TIME);
        let time = CLOCK_TIME
            .label_filled(&tokens, face.time.clone(), palette.ink)
            .max_lines(1);
        // The time stays centred; the period hangs off its right edge on the same baseline (`AuthClock.qml:337-368`).
        let time_box = rect()
            .width(Size::px(time_width))
            .height(Size::px(CLOCK_TIME.size.px() * CLOCK_TIME.leading))
            .child(time)
            .maybe_child(face.period.as_ref().map(|period| {
                rect()
                    .position(Position::new_absolute().left(time_width + 8.0).top(
                        CLOCK_TIME.size.px() * CLOCK_TIME.leading
                            - CLOCK_PERIOD.size.px() * CLOCK_PERIOD.leading
                            - 12.0,
                    ))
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
                clock.text_shadow(TextShadow::new(
                    Color::BLACK.with_af32(0.4),
                    (0.0, 4.0),
                    6.0,
                ))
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

/// The monogram's hue, 0 to 1: `(hash * 31 + code) mod 360` over the name's UTF-16 units, divided by 360
/// (`UserAvatar.qml:282-287`).
pub fn monogram_hue(name: &str) -> f32 {
    let hash = name
        .encode_utf16()
        .fold(0_u32, |hash, unit| (hash * 31 + u32::from(unit)) % 360);
    hash as f32 / 360.0
}

/// `Qt.hsla(h, s, l, 1)`.
fn hsl(hue: f32, saturation: f32, lightness: f32) -> Color {
    let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
    let sector = hue * 6.0;
    let x = chroma * (1.0 - (sector.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match sector as u32 {
        0 => (chroma, x, 0.0),
        1 => (x, chroma, 0.0),
        2 => (0.0, chroma, x),
        3 => (0.0, x, chroma),
        4 => (x, 0.0, chroma),
        _ => (chroma, 0.0, x),
    };
    let m = lightness - chroma / 2.0;
    let byte = |value: f32| ((value + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    Color::from_rgb(byte(r), byte(g), byte(b))
}

/// The monogram's gradient, top and bottom (`UserAvatar.qml:288-289`).
pub fn monogram_colours(name: &str) -> (Color, Color) {
    if name.trim().is_empty() {
        return (
            Color::from_rgb(0xb8, 0xbe, 0xc6),
            Color::from_rgb(0x8d, 0x94, 0x9c),
        );
    }
    let hue = monogram_hue(name);
    (hsl(hue, 0.42, 0.72), hsl(hue, 0.48, 0.52))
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
        let palette = SessionPalette::lock(&tokens);
        let size = self.size;
        let letters = initials(&self.name);
        let (top, bottom) = monogram_colours(&self.name);
        let single = letters.chars().count() < 2;
        let letter_style = TextStyle {
            size: TextSize::Lg,
            weight: FontWeight::MEDIUM,
            ink: Ink::Desk(DeskPaint::Text),
            leading: 1.21,
            tracking: if single { 0.0 } else { -1.0 },
            tabular: false,
            mono: false,
        };
        let monogram = gradient_fill(
            rect().width(Size::fill()).height(Size::fill()).center(),
            LinearGradient::new()
                .angle(0.0)
                .stop(GradientStop::new(top, 0.0))
                .stop(GradientStop::new(bottom, 100.0)),
        )
        .child(
            letter_style
                .label_filled(&tokens, letters, Color::WHITE)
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
            .corner_radius(size / 2.0)
            .maybe(!tokens.reduce_transparency, |avatar| {
                avatar.shadow(
                    Shadow::new()
                        .position(ShadowPosition::Normal)
                        .y(6.0)
                        .blur(18.0)
                        .color(Color::BLACK.with_af32(0.35)),
                )
            })
            .child(
                rect()
                    .width(Size::fill())
                    .height(Size::fill())
                    .corner_radius(size / 2.0)
                    .overflow(Overflow::Clip)
                    .child(picture),
            )
            .child(ring.position(Position::new_absolute().top(0.0).left(0.0)))
    }
}

// ---- The link ------------------------------------------------------------------------------------------------------------

/// A quiet text button for the lock (`SessionLink.qml`): no surface at rest, a translucent white pill on hover, keyboard
/// focus and press.
pub fn session_link(text: impl Into<String>, on_press: impl Into<EventHandler<()>>) -> SessionLink {
    SessionLink {
        text: text.into(),
        on_press: on_press.into(),
    }
}

/// See [`session_link`].
#[derive(PartialEq)]
pub struct SessionLink {
    text: String,
    on_press: EventHandler<()>,
}

impl Component for SessionLink {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let palette = SessionPalette::lock(&tokens);
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let press = use_press();
        let on_press = self.on_press.clone();
        let key_press = self.on_press.clone();
        let focused = focus() == Focus::Keyboard;
        let fill_colour = if pressing() {
            palette.link_pressed
        } else if hovering() || focused {
            palette.link_hover
        } else {
            Color::TRANSPARENT
        };
        let label = TextStyle {
            size: TextSize::Dense,
            weight: FontWeight::NORMAL,
            ink: Ink::Desk(DeskPaint::Text),
            leading: 1.21,
            tracking: 0.0,
            tabular: false,
            mono: false,
        }
        .label_filled(&tokens, self.text.clone(), Color::WHITE)
        .max_lines(1);
        let face = rect()
            .width(Size::px(text_width(&self.text, LINK_LABEL) + 20.0))
            .height(Size::px(LINK_HEIGHT))
            .center()
            .corner_radius(LINK_HEIGHT / 2.0)
            .background(fill_colour)
            .child(label);
        let face = if focused {
            outlined_frame(face, LINK_HEIGHT / 2.0, palette.link_ring, None)
        } else {
            face
        };
        face.component("SessionLink")
            .a11y_id(a11y_id)
            .a11y_focusable(use_enabled(true))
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
                if press.tap(&event) {
                    on_press.call(());
                }
            })
            .on_key_down(move |event: Event<KeyboardEventData>| {
                // `SessionLink.qml` is an `AbstractButton`: Space activates it and Return does not.
                if matches!(&event.key, Key::Character(text) if text == " ") {
                    event.stop_propagation();
                    key_press.call(());
                }
            })
    }
}

/// The label of a link: 12 px (`Theme.fontSmall`).
const LINK_LABEL: TextStyle = TextStyle {
    size: TextSize::Dense,
    weight: FontWeight::NORMAL,
    ink: Ink::Desk(DeskPaint::Text),
    leading: 1.21,
    tracking: 0.0,
    tabular: false,
    mono: false,
};

// ---- The field ---------------------------------------------------------------------------------------------------------

/// The field's text style: 13 px (`Theme.fontSmall + 1`, `AuthCard.qml:205`).
/// The blur of the wallpaper behind the field: `MultiEffect` with `blur: 1`, `blurMax: 48` and `blurMultiplier: 1.2`
/// (`SessionGlass.qml:53-61`) is a Gaussian of about a third of 48 x 1.2 px.
const FIELD_BLUR: f32 = 19.0;
/// The saturation the effect adds (`SessionGlass.qml:61`).
const FIELD_SATURATION: f32 = 0.15;
/// How far behind its siblings a picture is painted. Freya paints a node by its depth in the tree before the order of the source,
/// and an image sits in nested boxes, so without this it would be drawn over the scrim or the glass that follow it.
const PICTURE_LAYER: i16 = -6;
/// The tint behind a wallpaper, further back than the picture.
const TINT_LAYER: i16 = -12;

const FIELD_TEXT: TextStyle = TextStyle {
    size: TextSize::Sm,
    weight: FontWeight::NORMAL,
    ink: Ink::Desk(DeskPaint::Text),
    leading: 1.21,
    tracking: 0.0,
    tabular: false,
    mono: false,
};

/// The response field of the lock (`AuthCard.qml:190-291`): a glass pill with the answer as dots, a caret while it has the
/// keyboard, the prompt where nothing is typed, and an arrow that sends the answer once there is one.
pub fn session_field(view: FieldView, on_submit: impl Into<EventHandler<()>>) -> SessionField {
    SessionField {
        view,
        on_submit: on_submit.into(),
    }
}

/// See [`session_field`].
#[derive(PartialEq)]
pub struct SessionField {
    view: FieldView,
    on_submit: EventHandler<()>,
}

impl Component for SessionField {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let palette = SessionPalette::lock(&tokens);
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

        let motion = DeskMotion::Quick.duration(&tokens);
        let focus_now = if view.focused { 1.0 } else { 0.0 };
        let focus = use_tween_with(focus_now, focus_now, motion, Function::Linear);
        let outline = dim(lerp(
            palette.glass_outline,
            palette.glass_outline_focus,
            focus,
        ));

        // The caret blinks while the field has the keyboard and can take an answer. Under reduced motion it stands still.
        let phase = use_cycle(CARET_PERIOD_MS);
        let blink_on = tokens.reduced_motion || phase < 0.5;
        let caret_shown = view.focused && view.enabled && blink_on;

        let shown = view.text.shown();
        let room = FIELD_WIDTH - FIELD_LEFT - FIELD_RIGHT;
        let text_end = text_width(&shown, FIELD_TEXT);
        let empty = view.text.is_empty();

        let text_layer = rect()
            .position(Position::new_absolute().top(0.0).left(FIELD_LEFT))
            .width(Size::px(room))
            .height(Size::px(FIELD_HEIGHT))
            .overflow(Overflow::Clip)
            .main_align(Alignment::Center)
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
        let caret = rect()
            .position(
                Position::new_absolute()
                    .top((FIELD_HEIGHT - FIELD_TEXT.size.px() * 1.21) / 2.0)
                    .left(FIELD_LEFT + text_end.min(room)),
            )
            .width(Size::px(1.0))
            .height(Size::px(FIELD_TEXT.size.px() * 1.21))
            .background(palette.ink);

        let arrow = (!empty).then(|| {
            let on_submit = self.on_submit.clone();
            let enabled = view.enabled;
            rect()
                .a11y_role(AccessibilityRole::Button)
                .a11y_alt(view.submit_label.clone())
                .a11y_focusable(false)
                .position(
                    Position::new_absolute()
                        .top((FIELD_HEIGHT - ARROW) / 2.0)
                        .right(ARROW_INSET),
                )
                .width(Size::px(ARROW))
                .height(Size::px(ARROW))
                .corner_radius(ARROW / 2.0)
                .center()
                .background(if pressing() {
                    dim(palette.arrow_pressed)
                } else {
                    dim(palette.arrow)
                })
                .child(
                    symbolic_icon("go-next-symbolic")
                        .size(IconSize::Mark)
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
                })
        });

        let surface = outlined_frame(
            rect()
                .width(Size::fill())
                .height(Size::fill())
                .background(dim(palette.glass)),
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
                // A node is painted by its depth in the tree first, so the picture, which sits in nested boxes, would be drawn
                // over the glass and the text that come after it; a layer behind its siblings keeps the order of the source.
                rect()
                    .layer(Layer::Relative(PICTURE_LAYER))
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .width(Size::px(FIELD_WIDTH))
                    .height(Size::px(FIELD_HEIGHT))
                    .corner_radius(FIELD_HEIGHT / 2.0)
                    .overflow(Overflow::Clip)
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
            .width(Size::px(FIELD_WIDTH))
            .height(Size::px(FIELD_HEIGHT))
            .on_sized(move |event: Event<SizedEventData>| {
                at.set_if_modified((event.area.min_x(), event.area.min_y()));
            })
            .maybe_child(backdrop)
            .child(surface)
            .child(text_layer)
            .maybe_child(caret_shown.then_some(caret))
            .maybe_child(arrow)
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
    }
}

/// See [`session_card`].
#[derive(PartialEq)]
pub struct SessionCard {
    view: CardView,
    width: f32,
    on_submit: EventHandler<()>,
    on_retry: EventHandler<()>,
}

impl SessionCard {
    /// The card's width: `min(screen - 40, 480)`.
    pub fn width(mut self, width: f32) -> Self {
        self.width = width.min(SESSION_CARD_WIDTH);
        self
    }
}

impl Component for SessionCard {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let palette = SessionPalette::lock(&tokens);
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
        let name = DESK_HEADING_WHITE
            .label_filled(&tokens, view.name.clone(), palette.ink)
            .max_lines(1)
            .text_overflow(TextOverflow::Ellipsis)
            .text_align(TextAlign::Center)
            .width(Size::fill());
        let status = STATUS_TEXT
            .paragraph(&tokens, view.status.clone())
            .color(if view.error {
                palette.danger
            } else {
                palette.ink_muted
            })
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
                        label.text_shadow(TextShadow::new(
                            Color::BLACK.with_af32(0.45),
                            (0.0, 1.0),
                            3.0,
                        ))
                    })
                    .a11y_role(AccessibilityRole::Heading)
                    .child(name),
            )
            .child(
                rect()
                    .width(Size::fill())
                    .margin(Gaps::new(-2.0, 0.0, 0.0, 0.0))
                    .opacity(pulse)
                    .a11y_role(AccessibilityRole::Label)
                    .a11y_alt(view.status.clone())
                    .child(status),
            )
            .child(
                rect()
                    .margin(Gaps::new(4.0, 0.0, 0.0, 0.0))
                    .offset_x(shake)
                    .child(session_field(view.field.clone(), self.on_submit.clone())),
            )
            .maybe_child(
                view.retry
                    .then(|| session_link("Try again", self.on_retry.clone())),
            )
    }
}

const DESK_HEADING_WHITE: TextStyle = TextStyle {
    size: TextSize::Lg,
    weight: FontWeight::SEMI_BOLD,
    ink: Ink::Desk(DeskPaint::Text),
    leading: 1.21,
    tracking: 0.0,
    tabular: false,
    mono: false,
};

/// The status line: 12 px (`Theme.fontSmall`, `AuthCard.qml:159`).
const STATUS_TEXT: TextStyle = LINK_LABEL;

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
        let (top, bottom) = SessionPalette::tint(&tokens);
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
            .overflow(Overflow::Clip)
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
        gradient_fill(
            rect()
                .component("SessionScrim")
                .width(Size::fill())
                .height(Size::fill()),
            LinearGradient::new()
                .angle(0.0)
                .stop(GradientStop::new(Color::BLACK.with_af32(0.22), 0.0))
                .stop(GradientStop::new(Color::BLACK.with_af32(0.04), 50.0))
                .stop(GradientStop::new(Color::BLACK.with_af32(0.42), 100.0)),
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
}

impl SessionScreen {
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

        let (tint_top, tint_bottom) = SessionPalette::tint(&tokens);
        let background = rect()
            .position(Position::new_absolute().top(0.0).left(0.0))
            .width(Size::px(width))
            .height(Size::px(height))
            .overflow(Overflow::Clip)
            .child(gradient_fill(
                rect()
                    .layer(Layer::Relative(TINT_LAYER))
                    .width(Size::fill())
                    .height(Size::fill()),
                LinearGradient::new()
                    .angle(0.0)
                    .stop(GradientStop::new(tint_top, 0.0))
                    .stop(GradientStop::new(tint_bottom, 100.0)),
            ))
            .maybe_child(self.view.wallpaper.as_ref().map(|path| {
                rect()
                    .layer(Layer::Relative(PICTURE_LAYER))
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .width(Size::px(width))
                    .height(Size::px(height))
                    .scale(zoom)
                    .child(
                        ImageViewer::new(path.clone())
                            .width(Size::px(width))
                            .height(Size::px(height))
                            .aspect_ratio(AspectRatio::Max)
                            .image_cover(ImageCover::Center),
                    )
            }))
            .maybe_child(self.view.wallpaper.as_ref().map(|_| {
                rect()
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .width(Size::px(width))
                    .height(Size::px(height))
                    .opacity(scrim)
                    .child(session_scrim())
            }));

        let clock_top = (height * 0.08).round();
        let clock = rect()
            .position(Position::new_absolute().top(clock_top).left(0.0))
            .width(Size::px(width))
            .tw(&tokens, &[flex_col(), items(Align::Center)])
            .opacity(fade)
            .offset_y(clock_shift)
            .child(session_clock(self.view.clock.clone()));

        let mut card_view = self.view.card.clone();
        card_view.field.backdrop = self.view.wallpaper.clone().map(|picture| FieldBackdrop {
            picture,
            screen: (width, height),
        });
        let card_width = (width - 40.0).min(SESSION_CARD_WIDTH);
        let card = rect()
            .position(
                Position::new_absolute()
                    .bottom((height * 0.10).round())
                    .left(((width - card_width) / 2.0).max(0.0)),
            )
            .opacity(fade)
            .offset_y(card_shift)
            .scale(card_scale)
            .child(
                session_card(card_view, self.on_submit.clone(), self.on_retry.clone())
                    .width(card_width),
            );

        rect()
            .component("SessionScreen")
            .width(Size::fill())
            .height(Size::fill())
            .overflow(Overflow::Clip)
            .on_sized(move |event: Event<SizedEventData>| {
                size.set_if_modified((event.area.width(), event.area.height()));
            })
            .child(background)
            .child(clock)
            .child(card)
            .maybe_child(self.top.clone().map(|bar| {
                rect()
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .width(Size::px(width))
                    .opacity(fade)
                    .child(bar)
            }))
            .maybe_child(self.overlay.clone().map(|overlay| {
                rect()
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .width(Size::px(width))
                    .height(Size::px(height))
                    .child(overlay)
            }))
    }
}

// ---- The bar ------------------------------------------------------------------------------------------------------------

/// What the lock's bar shows (`StatusBar.qml` in the locked context).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BarView {
    /// `ddd d MMM`, the first label of the clock pill.
    pub date: String,
    /// The time, `hh:mm`, the second label.
    pub time: String,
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
/// The menu's width (`InputSourceSelector.qml`, `popupWidth`).
const LAYOUT_MENU_WIDTH: f32 = 260.0;
/// The room each side of the label in the selector (`Theme.barPrimaryPadding`).
const LAYOUT_PAD: f32 = 16.0;
/// The colour of the error words under the rows (`InputSourceSelector.qml`, `#f4a340`).
fn layout_warning() -> Color {
    Color::from_rgb(0xf4, 0xa3, 0x40)
}

/// The menu of `view`: the heading, a row for each layout, the error when there is one.
fn layout_menu(view: &LayoutView, on_select: &EventHandler<usize>, lit: usize) -> DeskMenu {
    // Called while the pill renders: the rows hold event handlers, which need the render's scope, so a press or an effect
    // cannot build them.
    let tokens = tokens_now();
    let line = DESK_CAPTION.leading * TextSize::Dense.px();
    let mut rows = vec![desk_menu_content(
        rect()
            .padding(Gaps::new(4.0, 8.0, 4.0, 8.0))
            .child(DESK_CAPTION.label(&tokens, "Keyboard layout").max_lines(1)),
        line + 8.0,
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
            rect().padding(Gaps::new(4.0, 8.0, 4.0, 8.0)).child(
                DESK_CAPTION
                    .label_filled(&tokens, error.clone(), layout_warning())
                    .max_lines(3),
            ),
            3.0 * line + 8.0,
        ));
    }
    let menu = desk_menu(rows)
        .compact()
        .fixed_width(LAYOUT_MENU_WIDTH)
        .name("Keyboard layout");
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
            .map_or("Language unavailable", |choice| choice.name.as_str())
            .to_owned();
        let mut tip_task = use_state(|| None::<TaskHandle>);
        use_side_effect_with_deps(&tip_wanted, move |&wanted: &bool| {
            if let Some(task) = tip_task.write().take() {
                task.cancel();
            }
            if !wanted {
                overlays.hide_desk_tip();
                return;
            }
            let bubble = tooltip_bubble(tip_name.clone()).supporting("Super + Space to switch");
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
        let name = view
            .current
            .and_then(|index| view.choices.get(index))
            .map_or("unavailable", |choice| choice.name.as_str());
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
        let label = rect().width(Size::px(widest)).center().child(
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
            .width(Size::px(widest + 2.0 * LAYOUT_PAD))
            .a11y_id(a11y_id)
            .a11y_focusable(enabled)
            .a11y_enabled(enabled)
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(format!("Keyboard layout {name}"))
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
            "Notifications",
            |()| {},
        )
        .bar();
        let search = rect().opacity(0.4).child(
            desk_icon_button("system-search-symbolic", "Search", |()| {})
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
                    .maybe_child(keyboard)
                    .maybe_child(controls)
                    .child(bell),
            )
            .child(
                rect()
                    .position(Position::new_absolute().bottom(0.0).left(0.0))
                    .height(Size::px(1.0))
                    .tw(&tokens, &[w_full(), bg(Paint::Desk(DeskPaint::BarDivider))]),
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
            .center()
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
    fn the_hue_follows_the_name_as_the_qml_hashes_it() {
        // `(hash * 31 + code) mod 360` over "node": n=110, o=111, d=100, e=101.
        let expected = ((((110 * 31 + 111) % 360) * 31 + 100) % 360 * 31 + 101) % 360;
        assert_eq!(monogram_hue("node"), expected as f32 / 360.0);
        assert!(
            (monogram_hue("node") - 2.0 / 360.0).abs() < 1e-6,
            "the reference account is the hue of 2 degrees"
        );
    }

    #[test]
    fn an_unnamed_account_is_grey() {
        assert_eq!(
            monogram_colours("  "),
            (
                Color::from_rgb(0xb8, 0xbe, 0xc6),
                Color::from_rgb(0x8d, 0x94, 0x9c)
            )
        );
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

    #[test]
    fn hsl_matches_the_primary_cases() {
        assert_eq!(hsl(0.0, 1.0, 0.5), Color::from_rgb(255, 0, 0));
        assert_eq!(hsl(1.0 / 3.0, 1.0, 0.5), Color::from_rgb(0, 255, 0));
        assert_eq!(hsl(0.0, 0.0, 0.5), Color::from_rgb(128, 128, 128));
    }
}
