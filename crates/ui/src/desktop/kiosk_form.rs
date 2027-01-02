//! The pieces a kiosk page is made of, beside the card of [`super::kiosk`]: wrapped body text, a boxed notice, a pill (the badge of a
//! chosen card, the chips of what it holds), a large choice row, a labelled switch, a pill text field with its caption and message, a
//! scrolling body with a fade and a bar, and a log. `InstallerText.qml`, `InstallerNotice.qml` (`ShellNotice.qml`), the pills of
//! `InstallerDiskPage.qml`, `InstallerOption.qml` (`SessionRow.qml`), `InstallerSwitchRow.qml`, `InstallerField.qml`,
//! `InstallerScroll.qml` and `InstallerLog.qml`.
//!
//! Each takes `ui`, the scale of the card it sits on ([`KioskMetrics::ui_scale`](super::KioskMetrics::ui_scale)): every size
//! below is `round(px * ui)`, so the pieces grow with the card as the QML's do. They are general: a first-run setup or a login
//! built on the kiosk card uses the same ones.

use std::path::PathBuf;
use std::rc::Rc;

use freya::animation::*;
use freya::prelude::*;

use super::session::{session_avatar, use_run};
use super::symbolic::symbolic_icon;
use super::{control_switch, paint};
use crate::component::ComponentName;
use crate::controls::press::use_press;
use crate::motion::use_tween_with;
use crate::style::desktop::{
    CLEAR, DESK_TEXT, DeskMotion, clipped, filled_round, inner_ring, outlined_frame, px_inherit,
    px_label, px_paragraph, px_qml_paragraph, white,
};
use crate::style::*;
use crate::surface::{is_activation_key, use_tokens};
use crate::theme::Tokens;
use crate::typography::Leading;

fn scaled(px: f32, ui: f32) -> f32 {
    (px * ui).round()
}

/// The colour of a piece of text or of a notice's edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KioskTone {
    /// The muted ink: body text.
    Muted,
    /// The text colour.
    Text,
    /// The accent: an information notice.
    Info,
    Success,
    Warning,
    Danger,
}

impl KioskTone {
    fn colour(self, tokens: &Tokens) -> Color {
        match self {
            KioskTone::Muted => DeskPaint::Muted.color(tokens),
            KioskTone::Text => DeskPaint::Text.color(tokens),
            KioskTone::Info => Paint::Accent.color(tokens),
            KioskTone::Success => DeskPaint::Success.color(tokens),
            KioskTone::Warning => DeskPaint::Warning.color(tokens),
            KioskTone::Danger => DeskPaint::Danger.color(tokens),
        }
    }
}

// ---- Text ----------------------------------------------------------------------------------------------------------------

/// Wrapped body text, 18 px at `ui`, muted unless a tone says otherwise (`InstallerText.qml`).
pub fn kiosk_text(text: impl Into<String>, ui: f32) -> KioskText {
    KioskText {
        text: text.into(),
        ui,
        tone: KioskTone::Muted,
        size: 18.0,
        semibold: false,
        single_line: false,
        fit: false,
        centre: false,
        mono: false,
    }
}

/// See [`kiosk_text`].
#[derive(PartialEq)]
pub struct KioskText {
    text: String,
    ui: f32,
    tone: KioskTone,
    size: f32,
    semibold: bool,
    single_line: bool,
    fit: bool,
    centre: bool,
    mono: bool,
}

impl KioskText {
    pub fn tone(mut self, tone: KioskTone) -> Self {
        self.tone = tone;
        self
    }

    /// The size at scale 1, when it is not the body's 18 (a group's title is 20, a caption 15).
    pub fn size(mut self, px: f32) -> Self {
        self.size = px;
        self
    }

    pub fn semibold(mut self) -> Self {
        self.semibold = true;
        self
    }

    /// One line, cut with an ellipsis where it does not fit.
    pub fn single_line(mut self) -> Self {
        self.single_line = true;
        self
    }

    /// As wide as the text, not as wide as the room.
    pub fn fit(mut self) -> Self {
        self.fit = true;
        self
    }

    pub fn centre(mut self) -> Self {
        self.centre = true;
        self
    }

    /// In the monospace face.
    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }
}

impl Component for KioskText {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut style = if self.semibold {
            DESK_TEXT.semibold()
        } else {
            DESK_TEXT
        };
        style.mono = self.mono;
        let px = scaled(self.size, self.ui);
        let colour = self.tone.colour(&tokens);
        let body: Element = if self.single_line {
            let label = px_label(style, &tokens, self.text.clone(), px, colour)
                .max_lines(1)
                .text_overflow(TextOverflow::Ellipsis);
            if self.fit {
                label.into_element()
            } else {
                label.width(Size::fill()).into_element()
            }
        } else {
            let paragraph = px_paragraph(
                style,
                &tokens,
                self.text.clone(),
                px,
                Leading::NATURAL,
                colour,
            );
            let paragraph = if self.centre {
                paragraph.text_align(TextAlign::Center)
            } else {
                paragraph
            };
            if self.fit {
                paragraph.into_element()
            } else {
                paragraph.width(Size::fill()).into_element()
            }
        };
        let frame = rect().component("KioskText");
        if self.fit {
            frame.child(body)
        } else {
            frame.width(Size::fill()).child(body)
        }
    }
}

// ---- Notice --------------------------------------------------------------------------------------------------------------

/// A boxed message with a title and a body (`ShellNotice.qml` at `unit` `ui`): the tone sets the edge (0.55), the tint (0.12), the
/// glyph and the title's colour, so the meaning never rests on colour alone.
pub fn kiosk_notice(
    tone: KioskTone,
    title: impl Into<String>,
    body: impl Into<String>,
    ui: f32,
) -> KioskNotice {
    KioskNotice {
        tone,
        title: title.into(),
        body: body.into(),
        ui,
    }
}

/// See [`kiosk_notice`].
#[derive(PartialEq)]
pub struct KioskNotice {
    tone: KioskTone,
    title: String,
    body: String,
    ui: f32,
}

impl Component for KioskNotice {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let ui = self.ui;
        let accent = match self.tone {
            // A body text tone is not a notice's: it reads as the plain information notice.
            KioskTone::Muted | KioskTone::Text => KioskTone::Info,
            tone => tone,
        };
        let colour = accent.colour(&tokens);
        let glyph = match accent {
            KioskTone::Danger => "dialog-error-symbolic",
            KioskTone::Warning => "dialog-warning-symbolic",
            KioskTone::Success => "object-select-symbolic",
            _ => "dialog-information-symbolic",
        };
        let inset = scaled(18.0, ui);
        let spoken = if self.title.is_empty() || self.body.is_empty() {
            format!("{}{}", self.title, self.body)
        } else {
            format!("{}. {}", self.title, self.body)
        };
        let title = (!self.title.is_empty()).then(|| {
            px_paragraph(
                DESK_TEXT.semibold(),
                &tokens,
                self.title.clone(),
                scaled(18.0, ui),
                Leading::NATURAL,
                colour,
            )
            .width(Size::fill())
        });
        // `ShellNotice.qml:74`: the body has `lineHeight: 1.2`.
        let body = (!self.body.is_empty()).then(|| {
            px_qml_paragraph(
                DESK_TEXT,
                &tokens,
                self.body.clone(),
                scaled(16.0, ui),
                1.2,
                DeskPaint::Text.color(&tokens),
            )
        });
        let text = rect()
            .width(Size::flex(1.0))
            .tw(
                &tokens,
                &[
                    flex_col(),
                    gap(Space::new(scaled(4.0, ui), scaled(4.0, ui))),
                ],
            )
            .maybe_child(title)
            .maybe_child(body);
        let row = rect()
            .width(Size::fill())
            .tw(
                &tokens,
                &[
                    flex_row(),
                    grow_children(),
                    items(Align::Center),
                    gap(Space::new(scaled(12.0, ui), scaled(12.0, ui))),
                    px(Space::new(inset, inset)),
                    py(Space::new(scaled(12.0, ui), scaled(12.0, ui))),
                ],
            )
            .child(symbolic_icon(glyph).edge(scaled(20.0, ui)).colour(colour))
            .child(text);
        let boxed = outlined_frame(
            filled_round(row, 12.0, colour.with_af32(0.12)),
            12.0,
            colour.with_af32(0.55),
            None,
        );
        boxed
            .component("KioskNotice")
            .a11y_role(match accent {
                KioskTone::Danger | KioskTone::Warning => AccessibilityRole::Alert,
                _ => AccessibilityRole::Label,
            })
            .a11y_alt(spoken)
    }
}

// ---- Pill ----------------------------------------------------------------------------------------------------------------

/// The accent badge of a chosen card (`selectedPill` of `InstallerDiskPage.qml`): 28 px high at scale 1, as wide as its word and
/// 10 px at each side, the word white, 14 px, semibold, on the accent. A card puts it at the trailing end of its title row.
pub fn kiosk_badge(text: impl Into<String>, ui: f32) -> KioskPill {
    KioskPill {
        text: text.into(),
        ui,
        look: PillLook::Badge,
        tone: KioskTone::Text,
        outlined: false,
    }
}

/// A chip: what a card holds, as a rounded label (the partition chips of `InstallerDiskPage.qml`): 26 px high at scale 1, as wide as
/// its text and 8 px at each side, 14 px, on the white at 0.10 or, [outlined](KioskPill::outlined), on nothing with a 1 px edge of
/// the white at 0.30.
pub fn kiosk_chip(text: impl Into<String>, ui: f32) -> KioskPill {
    KioskPill {
        text: text.into(),
        ui,
        look: PillLook::Chip,
        tone: KioskTone::Text,
        outlined: false,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PillLook {
    Badge,
    Chip,
}

/// See [`kiosk_badge`] and [`kiosk_chip`].
#[derive(PartialEq)]
pub struct KioskPill {
    text: String,
    ui: f32,
    look: PillLook,
    tone: KioskTone,
    outlined: bool,
}

impl KioskPill {
    /// The colour of a chip's text (the text colour unless this says otherwise); a badge's word is always white.
    pub fn tone(mut self, tone: KioskTone) -> Self {
        self.tone = tone;
        self
    }

    /// A chip with an edge and no fill: what a card does not hold yet, such as its free space.
    pub fn outlined(mut self) -> Self {
        self.outlined = true;
        self
    }
}

impl Component for KioskPill {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let ui = self.ui;
        let badge = self.look == PillLook::Badge;
        let height = scaled(if badge { 28.0 } else { 26.0 }, ui);
        let inset = scaled(if badge { 10.0 } else { 8.0 }, ui);
        let label = px_label(
            if badge {
                DESK_TEXT.semibold()
            } else {
                DESK_TEXT
            },
            &tokens,
            self.text.clone(),
            scaled(14.0, ui),
            if badge {
                white(1.0)
            } else {
                self.tone.colour(&tokens)
            },
        )
        .max_lines(1);
        let frame = rect()
            .height(Size::px(height))
            .tw(
                &tokens,
                &[
                    flex_row(),
                    items(Align::Center),
                    justify(Align::Center),
                    px(Space::new(inset, inset)),
                ],
            )
            .child(label);
        let frame = if badge {
            filled_round(frame, height / 2.0, Paint::Accent.color(&tokens))
        } else if self.outlined {
            outlined_frame(frame, height / 2.0, white(0.30), None)
        } else {
            filled_round(frame, height / 2.0, white(0.10))
        };
        frame
            .component("KioskPill")
            .a11y_role(AccessibilityRole::Label)
            .a11y_alt(self.text.clone())
    }
}

// ---- Option --------------------------------------------------------------------------------------------------------------

/// A row's leading avatar or symbol disc, and the gap between it and the label (`SessionRow.qml:62-83`).
const LEADING: f32 = 24.0;
const LEADING_GAP: f32 = 10.0;

/// A large choice row (`InstallerOption.qml` over `SessionRow.qml`): a label, a one-line detail under it and a tick when chosen. A
/// chosen row is brighter and has an accent bar at its leading edge, so it reads without the tick; the keyboard focus draws a 2 px
/// white ring and never borrows the pointer's fill. With an [avatar](KioskOption::avatar) or an [icon](KioskOption::icon) before
/// the label, at 36 px high with a 13 px label and 6 px of inset, it is the login's account and session list row.
pub fn kiosk_option(
    label: impl Into<String>,
    ui: f32,
    on_press: impl Into<EventHandler<()>>,
) -> KioskOption {
    KioskOption {
        label: label.into(),
        detail: String::new(),
        selected: false,
        ticked: false,
        enabled: true,
        ui,
        height: 58.0,
        exact_height: None,
        label_px: 19.0,
        inset: 16.0,
        leading: None,
        on_press: on_press.into(),
    }
}

/// See [`kiosk_option`].
#[derive(PartialEq)]
pub struct KioskOption {
    label: String,
    detail: String,
    selected: bool,
    ticked: bool,
    enabled: bool,
    ui: f32,
    height: f32,
    exact_height: Option<f32>,
    label_px: f32,
    inset: f32,
    leading: Option<RowLeading>,
    on_press: EventHandler<()>,
}

/// What stands before a row's label (`SessionRow.qml:63-83`): an account's picture or a symbol in a disc.
#[derive(PartialEq)]
enum RowLeading {
    Avatar {
        name: String,
        picture: Option<PathBuf>,
    },
    Icon(String),
}

impl KioskOption {
    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    /// The row is the chosen one: brighter, semibold, with the accent bar.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// A tick at the trailing edge (the language of a list that has one).
    pub fn ticked(mut self, ticked: bool) -> Self {
        self.ticked = ticked;
        self
    }

    /// A disabled row is drawn at half strength and takes no press and no keyboard.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// The row's height at scale 1, when it is not 58 (the welcome page's rows fill their room).
    pub fn row_height(mut self, px: f32) -> Self {
        self.height = px;
        self
    }

    /// The row's height as measured, in logical pixels, for a list that fits its rows to the room it has.
    pub fn row_height_px(mut self, px: f32) -> Self {
        self.exact_height = Some(px);
        self
    }

    /// An account's round picture (a monogram where it has none), 24 px, before the label.
    pub fn avatar(mut self, name: impl Into<String>, picture: Option<PathBuf>) -> Self {
        self.leading = Some(RowLeading::Avatar {
            name: name.into(),
            picture,
        });
        self
    }

    /// A symbol in a 24 px disc of white at 0.16 before the label.
    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.leading = Some(RowLeading::Icon(icon.into()));
        self
    }

    /// The label's size at scale 1, when it is not 19.
    pub fn label_px(mut self, px: f32) -> Self {
        self.label_px = px;
        self
    }

    /// The room before the row's content at scale 1, when it is not 16.
    pub fn inset(mut self, px: f32) -> Self {
        self.inset = px;
        self
    }
}

impl Component for KioskOption {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let ui = self.ui;
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let press = use_press();
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let enabled = self.enabled;
        let down = enabled && pressing();
        let hovered = enabled && hovering();
        // Rest, hover, selected, selected and hovered, pressed: the white's share (`SessionRow.qml:36-45`), eased in 120 ms.
        let target = if down {
            0.30
        } else if self.selected {
            if hovered { 0.26 } else { 0.20 }
        } else if hovered {
            0.12
        } else {
            0.0
        };
        let ms = DeskMotion::Quick.duration(&tokens);
        let alpha = use_tween_with(target, target, ms, Function::Linear);
        let height = self.exact_height.unwrap_or_else(|| scaled(self.height, ui));
        let label_px = scaled(self.label_px, ui);
        let detail_px = (label_px * 0.82).round();
        let inset = scaled(self.inset, ui);
        let on_press = self.on_press.clone();
        let key_press = self.on_press.clone();
        let ink = white(1.0);

        let marker = self.selected.then(|| {
            filled_round(
                rect()
                    .position(Position::new_absolute().top(height * 0.25).left(3.0))
                    // ui-lint: allow(the marker is 3 px wide and half the row high SessionRow.qml)
                    .width(Size::px(3.0))
                    // ui-lint: allow(the marker is 3 px wide and half the row high SessionRow.qml)
                    .height(Size::px(height * 0.5)),
                1.5,
                Paint::Accent.color(&tokens),
            )
        });
        let texts = rect()
            .tw(&tokens, &[flex_col()])
            .child(
                px_label(
                    if self.selected {
                        DESK_TEXT.semibold()
                    } else {
                        DESK_TEXT
                    },
                    &tokens,
                    self.label.clone(),
                    label_px,
                    ink,
                )
                .max_lines(1),
            )
            .maybe_child((!self.detail.is_empty()).then(|| {
                px_label(
                    DESK_TEXT,
                    &tokens,
                    self.detail.clone(),
                    detail_px,
                    white(0.62),
                )
                .max_lines(1)
            }));
        let tick = self.ticked.then(|| {
            rect()
                .position(
                    Position::new_absolute()
                        .top((height - 12.0) / 2.0)
                        .right(10.0),
                )
                .child(
                    symbolic_icon("object-select-symbolic")
                        .size(IconSize::Mark)
                        .colour(ink),
                )
        });
        // The avatar or the symbol before the label: 24 px, 10 px from the text (`SessionRow.qml:58-83`).
        let leading = self.leading.as_ref().map(|leading| match leading {
            RowLeading::Avatar { name, picture } => session_avatar(name.clone(), picture.clone())
                .size(LEADING)
                .into_element(),
            RowLeading::Icon(name) => filled_round(
                rect()
                    // ui-lint: allow(the symbol's disc is 24 px, SessionRow.qml:70-76)
                    .width(Size::px(LEADING))
                    // ui-lint: allow(the symbol's disc is 24 px, SessionRow.qml:70-76)
                    .height(Size::px(LEADING))
                    .tw(&tokens, &[center()]),
                LEADING / 2.0,
                white(0.16),
            )
            .child(symbolic_icon(name.clone()).size(IconSize::Mark).colour(ink))
            .into_element(),
        });
        // The marker and the tick are placed against the face's own edges, so the padding belongs to an inner row.
        let row = rect()
            .width(Size::fill())
            .height(Size::fill())
            .tw(
                &tokens,
                &[
                    flex_row(),
                    items(Align::Center),
                    pl(Space::new(inset, inset)),
                    gap(Space::new(LEADING_GAP, LEADING_GAP)),
                ],
            )
            .maybe_child(leading)
            .child(texts);
        let face = filled_round(
            rect().width(Size::fill()).height(Size::px(height)),
            9.0,
            if alpha > 0.0 { white(alpha) } else { CLEAR },
        )
        .maybe_child(marker)
        .child(row)
        .maybe_child(tick);
        let face = if enabled && focus() == Focus::Keyboard {
            inner_ring(face, 9.0, 2.0, ink)
        } else {
            face
        };
        let face = face
            .component("KioskOption")
            .a11y_id(a11y_id)
            .a11y_focusable(enabled)
            .a11y_enabled(enabled)
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(self.label.clone());
        if !enabled {
            return face.opacity(0.5);
        }
        face.on_pointer_enter(move |_| hovering.set(true))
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
                if matches!(&event.key, Key::Character(text) if text == " ") {
                    event.stop_propagation();
                    key_press.call(());
                } else if is_activation_key(&event.key) {
                    // Return is the card's: it takes the primary action, as a focused row does in the QML.
                }
            })
    }
}

// ---- Switch row ----------------------------------------------------------------------------------------------------------

/// A labelled switch with an optional note under it (`InstallerSwitchRow.qml`): the label at 18 px, the switch at the trailing
/// edge, the note at 15 px muted. Disabled, the label and the switch dim.
pub fn kiosk_switch_row(
    label: impl Into<String>,
    checked: bool,
    ui: f32,
    on_toggle: impl Into<EventHandler<bool>>,
) -> KioskSwitchRow {
    KioskSwitchRow {
        label: label.into(),
        note: String::new(),
        checked,
        enabled: true,
        ui,
        on_toggle: on_toggle.into(),
    }
}

/// See [`kiosk_switch_row`].
#[derive(PartialEq)]
pub struct KioskSwitchRow {
    label: String,
    note: String,
    checked: bool,
    enabled: bool,
    ui: f32,
    on_toggle: EventHandler<bool>,
}

impl KioskSwitchRow {
    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.note = note.into();
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

impl Component for KioskSwitchRow {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let ui = self.ui;
        let ink = if self.enabled {
            DeskPaint::Text.color(&tokens)
        } else {
            DeskPaint::Muted.color(&tokens)
        };
        let row = rect()
            .width(Size::fill())
            .tw(
                &tokens,
                &[
                    flex_row(),
                    grow_children(),
                    items(Align::Center),
                    gap(S2),
                    min_h(Dim::Box7),
                ],
            )
            .child(
                rect().width(Size::flex(1.0)).child(
                    px_paragraph(
                        DESK_TEXT,
                        &tokens,
                        self.label.clone(),
                        scaled(18.0, ui),
                        Leading::NATURAL,
                        ink,
                    )
                    .width(Size::fill()),
                ),
            )
            .child(control_switch(self.checked, self.on_toggle.clone()).enabled(self.enabled));
        rect()
            .component("KioskSwitchRow")
            .width(Size::fill())
            .tw(&tokens, &[flex_col(), gap(Space::new(2.0, 2.0))])
            .child(row)
            .maybe_child((!self.note.is_empty()).then(|| {
                px_paragraph(
                    DESK_TEXT,
                    &tokens,
                    self.note.clone(),
                    scaled(15.0, ui),
                    Leading::NATURAL,
                    DeskPaint::Muted.color(&tokens),
                )
                .width(Size::fill())
            }))
    }
}

// ---- Field ---------------------------------------------------------------------------------------------------------------

/// The shake of a refused answer, in px at progress `at` (0 to 1) of three equal steps: 0, -8, 8, 0 (`GreeterScreen.qml:292-313`).
pub(super) fn refusal_shake(at: f32) -> f32 {
    const STEPS: [f32; 4] = [0.0, -8.0, 8.0, 0.0];
    let scaled = at.clamp(0.0, 1.0) * 3.0;
    let step = (scaled.floor() as usize).min(2);
    STEPS[step] + (STEPS[step + 1] - STEPS[step]) * (scaled - step as f32)
}

/// A text entry with an optional caption above it and a message below (`InstallerField.qml`): a pill 46 px high at scale 1 on
/// the elevated surface, a 1 px edge that is the accent while the field has the keyboard and the danger colour while it is
/// `invalid`. The text is the caller's, shown by `value` and reported by `on_change`; the field follows `value` when the caller
/// changes it (a username derived from a name), and when the caller [counts a change](KioskField::reset) that left `value` as it was.
/// Return calls `on_submit` and goes no further, so the card does not take it; Escape
/// leaves the field and goes on to the card. It is also the login's response and username field (`GreeterScreen.qml:167-280`):
/// 36 px high with a 13 px text and 12 px of padding, [disabled](KioskField::enabled) to 0.55 while no answer is asked for,
/// [asked for the keyboard](KioskField::focus_request) when a prompt arrives and [shaken](KioskField::refused) when an answer is
/// refused.
pub fn kiosk_field(
    value: impl Into<String>,
    ui: f32,
    on_change: impl Into<EventHandler<String>>,
) -> KioskField {
    KioskField {
        value: value.into(),
        ui,
        caption: String::new(),
        placeholder: String::new(),
        message: String::new(),
        invalid: false,
        password: false,
        max_length: None,
        height: 46.0,
        text_px: 17.0,
        padding: 14.0,
        enabled: true,
        focus: None,
        refusals: 0,
        reset: 0,
        on_change: on_change.into(),
        on_submit: None,
    }
}

/// See [`kiosk_field`].
#[derive(PartialEq)]
pub struct KioskField {
    value: String,
    ui: f32,
    caption: String,
    placeholder: String,
    message: String,
    invalid: bool,
    password: bool,
    max_length: Option<usize>,
    height: f32,
    text_px: f32,
    padding: f32,
    enabled: bool,
    focus: Option<u32>,
    refusals: u32,
    reset: u32,
    on_change: EventHandler<String>,
    on_submit: Option<EventHandler<()>>,
}

impl KioskField {
    pub fn caption(mut self, caption: impl Into<String>) -> Self {
        self.caption = caption.into();
        self
    }

    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// The message under the field, in the danger colour while the field is invalid and muted otherwise.
    pub fn message(mut self, message: impl Into<String>) -> Self {
        self.message = message.into();
        self
    }

    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    /// Shows a bullet for each character.
    pub fn password(mut self) -> Self {
        self.password = true;
        self
    }

    /// The most characters the field takes.
    pub fn max_length(mut self, characters: usize) -> Self {
        self.max_length = Some(characters);
        self
    }

    /// The field's height and its text size at scale 1 (a bigger entry: 60 and 24, 66 and 28).
    pub fn sizes(mut self, height: f32, text_px: f32) -> Self {
        self.height = height;
        self.text_px = text_px;
        self
    }

    /// The room before and after the text, in logical pixels, when it is not 14.
    pub fn padding(mut self, px: f32) -> Self {
        self.padding = px;
        self
    }

    /// A field that is not enabled takes no keys and is drawn at 0.55.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Takes the keyboard when the field is shown and whenever `request` changes while it is enabled: a prompt that comes asks for
    /// the answer where the person already is.
    pub fn focus_request(mut self, request: u32) -> Self {
        self.focus = Some(request);
        self
    }

    /// How many answers were refused so far: each new count shakes the field once, to the left, the right and back, 60 ms a step
    /// (`GreeterScreen.qml:281-313`). Under reduced motion it does not move.
    pub fn refused(mut self, refusals: u32) -> Self {
        self.refusals = refusals;
        self
    }

    /// How many times the caller itself changed the text so far: each new count makes the field show `value` again even when `value` is
    /// what it was before. A password that is typed and taken at Return in one frame never reaches the field as a value of its own, so
    /// without the count the field would keep the dots the person typed and the next answer would be added to them.
    pub fn reset(mut self, count: u32) -> Self {
        self.reset = count;
        self
    }

    /// Return in the field.
    pub fn on_submit(mut self, on_submit: impl Into<EventHandler<()>>) -> Self {
        self.on_submit = Some(on_submit.into());
        self
    }
}

impl Component for KioskField {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let ui = self.ui;
        let mut text = use_state(|| self.value.clone());
        // The caller's value is the truth: a change it makes (not one the typing made) is shown. A change that is made and undone
        // within one batch of the caller's messages leaves `value` as it was, so the caller counts it in `reset`.
        use_side_effect_with_deps(
            &(self.value.clone(), self.reset),
            move |(value, _): &(String, u32)| {
                if *text.peek() != *value {
                    text.set(value.clone());
                }
            },
        );
        let a11y_id = use_a11y();
        let height = scaled(self.height, ui);
        let text_px = scaled(self.text_px, ui);
        let enabled = self.enabled;
        let request = self.focus;
        use_side_effect_with_deps(
            &(request, enabled),
            move |&(request, enabled): &(Option<u32>, bool)| {
                if request.is_some() && enabled {
                    a11y_id.request_focus();
                }
            },
        );
        let step = DeskMotion::Quick.duration(&tokens) / 2;
        let moved = use_run(u64::from(self.refusals), step * 3);
        // A field that is mounted again (the page it is on came back) does not shake for a refusal it was not there for.
        let mounted_at = use_hook(|| self.refusals);
        let shake = if self.refusals == mounted_at {
            0.0
        } else {
            refusal_shake(moved)
        };
        let on_change = self.on_change.clone();
        let on_submit = self.on_submit.clone();
        let max_length = self.max_length;
        let colour = |paint: DeskPaint| Preference::Specific(paint.color(&tokens));
        let edge = if self.invalid {
            Preference::Specific(DeskPaint::Danger.color(&tokens))
        } else {
            Preference::Specific(white(0.12))
        };
        let focus_edge = if self.invalid {
            Preference::Specific(DeskPaint::Danger.color(&tokens))
        } else {
            Preference::Specific(Paint::Accent.color(&tokens))
        };
        let fill = Preference::Specific(DeskPaint::Elevated.color(&tokens));
        let colours = InputColorsThemePartial {
            background: Some(fill.clone()),
            focus_background: Some(fill),
            border_fill: Some(edge),
            focus_border_fill: Some(focus_edge),
            color: Some(colour(DeskPaint::Text)),
            placeholder_color: Some(colour(DeskPaint::Muted)),
        };
        let line = (text_px * 1.21).round();
        let layout = InputLayoutThemePartial {
            corner_radius: Some(Preference::Specific(CornerRadius::new_all(height / 2.0))),
            padding: Some(Preference::Specific(Gaps::new(
                ((height - line) / 2.0).max(0.0),
                self.padding,
                0.0,
                self.padding,
            ))),
        };
        let mut input = Input::new(text)
            .width(Size::fill())
            .height(Size::px(height))
            .theme_colors(colours)
            .theme_layout(layout)
            .a11y_id(a11y_id)
            .enabled(enabled)
            .a11y_invalid(self.invalid)
            .on_pre_key_down(move |event: Event<KeyboardEventData>| match &event.key {
                // Return is the field's: the card does not take it as the primary action (`KioskScreen.qml:169-184`).
                Key::Named(NamedKey::Enter) => {
                    event.stop_propagation();
                    true
                }
                // Escape is not the field's: it keeps the keyboard, and the card (which sees the key too) goes back when it can.
                Key::Named(NamedKey::Escape) => false,
                Key::Named(NamedKey::Shift) => true,
                Key::Named(NamedKey::Tab) => false,
                _ => {
                    event.stop_propagation();
                    event.prevent_default();
                    true
                }
            })
            .on_submit(move |_: String| {
                if let Some(on_submit) = &on_submit {
                    on_submit.call(());
                }
            })
            .on_validate(move |validator: InputValidator| {
                let typed = validator.text().clone();
                if max_length.is_some_and(|most| typed.chars().count() > most) {
                    validator.set_valid(false);
                    return;
                }
                on_change.call(typed);
                validator.set_valid(true);
            });
        if self.password {
            input = input.mode(InputMode::Hidden('\u{2022}'));
        }
        if !self.placeholder.is_empty() {
            input = input.placeholder(self.placeholder.clone());
        }
        let label = if self.placeholder.is_empty() {
            self.caption.clone()
        } else {
            self.placeholder.clone()
        };
        if !label.is_empty() {
            input = input.a11y_label(label);
        }
        let caption = (!self.caption.is_empty()).then(|| {
            px_label(
                DESK_TEXT,
                &tokens,
                self.caption.clone(),
                scaled(15.0, ui),
                DeskPaint::Muted.color(&tokens),
            )
        });
        let message = (!self.message.is_empty()).then(|| {
            px_paragraph(
                DESK_TEXT,
                &tokens,
                self.message.clone(),
                scaled(15.0, ui),
                Leading::NATURAL,
                if self.invalid {
                    DeskPaint::Danger.color(&tokens)
                } else {
                    DeskPaint::Muted.color(&tokens)
                },
            )
            .width(Size::fill())
        });
        rect()
            .component("KioskField")
            .width(Size::fill())
            .tw(&tokens, &[flex_col(), gap(S1)])
            .maybe_child(caption)
            .child(
                px_inherit(rect().width(Size::fill()), text_px)
                    .maybe(!enabled, |row| row.opacity(0.55))
                    .offset_x(shake)
                    .child(input),
            )
            .maybe_child(message)
    }
}

// ---- Scroll --------------------------------------------------------------------------------------------------------------

/// The room a scrolling body keeps free at the right for its bar, so a page does not reflow when it starts or stops overflowing
/// (`InstallerScroll.gutter`: `round(14 ui)`).
pub fn kiosk_gutter(ui: f32) -> f32 {
    scaled(14.0, ui)
}

/// A clipped body that scrolls when its content is taller than it (`InstallerScroll.qml`): a gutter of `round(14 ui)` is always
/// reserved at the right, an always-on bar of `round(8 ui)` sits at the right edge while the content overflows, and the bottom
/// edge fades into the card (36 px at scale 1, 120 ms) while more content waits below, so a row is never cut with nothing to say
/// there is more.
pub fn kiosk_scroll(content: impl Into<Element>, ui: f32) -> KioskScroll {
    KioskScroll {
        content: content.into(),
        ui,
    }
}

/// See [`kiosk_scroll`].
#[derive(PartialEq)]
pub struct KioskScroll {
    content: Element,
    ui: f32,
}

impl Component for KioskScroll {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let ui = self.ui;
        let mut viewport = use_state(|| (0.0_f32, 0.0_f32));
        let mut total = use_state(|| 0.0_f32);
        let scroll = use_scroll_controller(ScrollConfig::default);
        let (_, offset) = scroll.into();
        let (width, height) = viewport();
        let content = total();
        let overflowing = content > height + 0.5;
        let top = (-offset).max(0) as f32;
        let more_below = overflowing && top + height < content - 1.0;
        let gutter = kiosk_gutter(ui);
        let ms = DeskMotion::Quick.duration(&tokens);
        let fade_alpha = use_tween_with(
            if more_below { 1.0 } else { 0.0 },
            if more_below { 1.0 } else { 0.0 },
            ms,
            Function::Linear,
        );
        let surface = paint(DeskPaint::Popup).color(&tokens);
        let bar_width = scaled(8.0, ui);
        let bar = overflowing.then(|| {
            let ratio = (height / content).clamp(0.0, 1.0);
            let thumb = (height * ratio).max(bar_width);
            let travel = (height - thumb).max(0.0);
            let max_top = (content - height).max(1.0);
            let at = travel * (top / max_top).clamp(0.0, 1.0);
            filled_round(
                rect()
                    .position(Position::new_absolute().top(at).left(width - bar_width))
                    .width(Size::px(bar_width))
                    .height(Size::px(thumb)),
                bar_width / 2.0,
                white(0.30),
            )
        });
        let fade_height = scaled(36.0, ui);
        let fade = (fade_alpha > 0.0).then(|| {
            gradient_fill(
                rect()
                    .position(Position::new_absolute().top(height - fade_height).left(0.0))
                    .width(Size::px(width))
                    .height(Size::px(fade_height))
                    .opacity(fade_alpha)
                    .interactive(false),
                LinearGradient::new()
                    .angle(0.0)
                    .stop(GradientStop::new(surface.with_a(0), 0.0))
                    .stop(GradientStop::new(surface, 100.0)),
            )
        });
        let inner = rect()
            .width(Size::px((width - gutter).max(0.0)))
            .on_sized(move |event: Event<SizedEventData>| {
                total.set_if_modified(event.area.height())
            })
            .child(self.content.clone());
        let body = ScrollView::new_controlled(scroll)
            .width(Size::fill())
            .height(Size::fill())
            .show_scrollbar(false)
            .child(inner);
        clipped(
            rect()
                .component("KioskScroll")
                .width(Size::fill())
                .height(Size::fill()),
        )
        .on_sized(move |event: Event<SizedEventData>| {
            viewport.set_if_modified((event.area.width(), event.area.height()))
        })
        .child(body)
        .maybe_child(fade)
        .maybe_child(bar)
    }
}

// ---- Log -----------------------------------------------------------------------------------------------------------------

/// The install log (`InstallerLog.qml`): a box on the elevated surface with a 1 px edge, one monospace line for each entry, the
/// newest at the bottom. It scrolls, and stays at the bottom while lines arrive. A line is cut at the box's edge with an ellipsis
/// where the QML wrapped it anywhere: the list is virtual, so that every row is the same height.
pub fn kiosk_log(lines: Rc<Vec<String>>, ui: f32, height: f32) -> KioskLog {
    KioskLog { lines, ui, height }
}

/// See [`kiosk_log`].
#[derive(PartialEq)]
pub struct KioskLog {
    lines: Rc<Vec<String>>,
    ui: f32,
    height: f32,
}

impl Component for KioskLog {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let ui = self.ui;
        let scroll = use_scroll_controller(ScrollConfig::default);
        let px = scaled(18.0, ui);
        let row = (px * 1.25).round() + 4.0;
        let count = self.lines.len();
        let mut scroll_end = scroll;
        use_side_effect_with_deps(&count, move |_: &usize| {
            scroll_end.scroll_to(ScrollPosition::End, Direction::Vertical);
        });
        let list = VirtualScrollView::new_with_data_controlled(
            self.lines.clone(),
            move |item, lines: &Rc<Vec<String>>| {
                let line = lines.get(item.index).cloned().unwrap_or_default();
                rect()
                    .key(item.index)
                    .child(LogRow { line, px })
                    .into_element()
            },
            scroll,
        )
        .length(count)
        .item_size(row)
        .show_scrollbar(true);
        let boxed = outlined_frame(
            filled_round(
                rect()
                    .width(Size::fill())
                    .height(Size::px(self.height))
                    .tw(&tokens, &[p(S2)]),
                12.0,
                DeskPaint::Elevated.color(&tokens),
            ),
            12.0,
            white(0.12),
            None,
        );
        clipped(boxed.component("KioskLog")).child(list)
    }
}

/// One line of the log.
#[derive(PartialEq)]
struct LogRow {
    line: String,
    px: f32,
}

impl Component for LogRow {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut style = DESK_TEXT;
        style.mono = true;
        rect().width(Size::fill()).child(
            px_label(
                style,
                &tokens,
                self.line.clone(),
                self.px,
                DeskPaint::Text.color(&tokens),
            )
            .max_lines(1)
            .text_overflow(TextOverflow::Ellipsis)
            .width(Size::fill()),
        )
    }
}
