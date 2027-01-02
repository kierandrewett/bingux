//! The desktop's interaction surface and action button: `ControlCentreButtonSurface.qml` and
//! `ActionButton.qml`.

use freya::prelude::*;

use crate::component::ComponentName;

use super::symbolic::symbolic_icon;
use crate::controls::path_label::text_width;
use crate::controls::press::use_press;
use crate::controls::{Segmented, Switch};
use crate::focus::use_takes_hand_off;
use crate::motion::Focusable;
use crate::style::desktop::space;
use crate::style::*;
use crate::surface::{is_activation_key, over, use_enabled, use_tokens};
use crate::theme::Tokens;

/// What a control surface shows (`ControlCentreButtonSurface.qml`'s `control` and `selected`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ControlState {
    pub hovered: bool,
    pub pressed: bool,
    pub selected: bool,
    pub enabled: bool,
    /// Keyboard focus: a 1 px accent line inside the face (`visualFocus`).
    pub focused: bool,
}

impl Default for ControlState {
    fn default() -> Self {
        Self {
            hovered: false,
            pressed: false,
            selected: false,
            enabled: true,
            focused: false,
        }
    }
}

/// The share of each state layer that shows (`ControlCentreButtonSurface.qml:31-45`): the
/// selection at 44 %, the hover at 42 % and the press at 72 %.
const SELECTED_LAYER: f32 = 0.44;
const HOVER_LAYER: f32 = 0.42;
const PRESSED_LAYER: f32 = 0.72;

/// The colour of `base` under the state layers of `ControlCentreButtonSurface.qml`: the
/// selection over it when selected, then the hover while the pointer is over an enabled
/// control that is not down, or the press while it is down. The layers are immediate: a delayed
/// hover colour reads as a flash when moving between compact controls.
pub fn state_fill(tokens: &Tokens, base: Color, state: ControlState) -> Color {
    let layer = |paint: DeskPaint, share: f32| {
        let colour = paint.color(tokens);
        colour.with_a((f32::from(colour.a()) * share).round() as u8)
    };
    let mut fill = base;
    if state.selected {
        fill = over(layer(DeskPaint::Selection, SELECTED_LAYER), fill);
    }
    if state.enabled && state.hovered && !state.pressed {
        fill = over(layer(DeskPaint::Hover, HOVER_LAYER), fill);
    }
    if state.enabled && state.pressed {
        fill = over(layer(DeskPaint::Pressed, PRESSED_LAYER), fill);
    }
    fill
}

/// The face of a control in the control centre and in popups: `base` under the state layers
/// ([`state_fill`]), rounded by `radius` (8 by default in the QML: [`Radius::Inner`]), and
/// the 1 px accent line inside it while it has keyboard focus. Fill its parent; it paints
/// nothing else. A row passes [`Radius::Control`] for a tile and [`Radius::Tab`] for a badge.
pub fn control_surface(tokens: &Tokens, base: Paint, state: ControlState, radius: Radius) -> Rect {
    let face = rect().expanded().tw(
        tokens,
        &[
            rounded(radius),
            fill(state_fill(tokens, base.color(tokens), state)),
        ],
    );
    if state.enabled && state.focused {
        face.tw(tokens, &[border(Line::Edge(Paint::Accent))])
    } else {
        face
    }
}

/// How loud an action is (`ActionButton.tone`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonTone {
    /// The quiet button.
    Quiet,
    /// The accent fill, for the one action a dialog or form wants done. Its ink is the accent
    /// darkened (`Qt.darker(accent, 4.5)`), never plain white.
    Primary,
    /// A tinted danger fill and danger ink, for an action that destroys or interrupts.
    Danger,
}

/// The desktop's action button (`ActionButton.qml`): 36 px high, 12 px of padding, an 8 px
/// corner (the card radius less its padding), a 16 px icon before and after a 14 px label, and
/// the keyboard focus ring inside its face. It is [`ButtonTone::Quiet`] on the
/// elevated surface (`flat` leaves the surface out until it is hovered).
#[derive(PartialEq)]
pub struct DeskButton {
    text: String,
    icon: Option<String>,
    trailing_icon: Option<String>,
    tone: ButtonTone,
    flat: bool,
    align_left: bool,
    enabled: bool,
    auto_focus: bool,
    compact: bool,
    height: Option<f32>,
    width: Option<f32>,
    name: Option<String>,
    short: bool,
    padding: Space,
    wrap_to: Option<f32>,
    selected: bool,
    radius: Option<f32>,
    wide: bool,
    on_press: EventHandler<()>,
}

/// A [`DeskButton`] labelled `text` that runs `on_press`.
pub fn desk_button(text: impl Into<String>, on_press: impl Into<EventHandler<()>>) -> DeskButton {
    DeskButton {
        text: text.into(),
        icon: None,
        trailing_icon: None,
        tone: ButtonTone::Quiet,
        flat: false,
        align_left: false,
        enabled: true,
        auto_focus: false,
        compact: false,
        height: None,
        width: None,
        name: None,
        short: false,
        padding: space::PAD,
        wrap_to: None,
        selected: false,
        radius: None,
        wide: false,
        on_press: on_press.into(),
    }
}

impl DeskButton {
    /// A symbolic icon before the label, by file name (see [`symbolic_icon`]).
    pub fn icon(mut self, name: impl Into<String>) -> Self {
        self.icon = Some(name.into());
        self
    }

    /// A symbolic icon after the label.
    pub fn trailing_icon(mut self, name: impl Into<String>) -> Self {
        self.trailing_icon = Some(name.into());
        self
    }

    pub fn tone(mut self, tone: ButtonTone) -> Self {
        self.tone = tone;
        self
    }

    /// No surface until it is hovered or pressed.
    pub fn flat(mut self) -> Self {
        self.flat = true;
        self
    }

    /// Put the content at the leading edge instead of the middle.
    pub fn align_left(mut self) -> Self {
        self.align_left = true;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Takes the keyboard when it is first shown: the default button of a dialog
    /// (`ShellDialogCard.focusDefault`).
    pub fn auto_focus(mut self, auto_focus: bool) -> Self {
        self.auto_focus = auto_focus;
        self
    }

    /// A height of `px` logical pixels, for a button whose height is measured at run time (a card that scales its footer), with
    /// the corner of any button.
    pub fn height_px(mut self, px: f32) -> Self {
        self.height = Some(px);
        self
    }

    /// The name assistive technology reads, for a button that has no text (a back arrow).
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// A width of `px` logical pixels, for a button whose width is measured at run time.
    pub fn width_px(mut self, px: f32) -> Self {
        self.width = Some(px);
        self
    }

    /// 28 px high with a 10 px corner (`NotificationHistoryPopup.qml`'s "Clear all").
    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    /// A height other than the default, with the corner of the default button: a call site's `implicitHeight` (the database
    /// pane's "Previous" and "Next" set 28).
    pub fn height(mut self, height: Dim) -> Self {
        self.height = Some(height.px());
        self
    }

    /// 32 px high, not 36, with the radius of any button (`implicitHeight: 32`, as the calendar's header sets on its two buttons).
    pub fn short(mut self) -> Self {
        self.short = true;
        self
    }

    /// `wrapLabel` with the button's width limit (the QML's `width: Math.min(parent.width, implicitWidth)`): a label that
    /// does not fit in `max_width` with its padding and glyphs wraps onto as many lines as it needs, each centred, and the
    /// button is `max_width` wide and as tall as the text plus 8 px above and below (at least 36 px,
    /// `implicitHeight: Math.max(36, label.implicitHeight + 16)`). A label that fits is the single line of any button.
    pub fn wrap_label(mut self, max_width: f32) -> Self {
        self.wrap_to = Some(max_width);
        self
    }

    /// The room left and right of the content, `horizontalPadding` (12 px, `space::PAD`, by default; a notification's
    /// buttons take `S2`, `Theme.gap`, as `NotificationStack.qml:1199` does).
    pub fn horizontal_padding(mut self, padding: Space) -> Self {
        self.padding = padding;
        self
    }

    /// The button is the chosen one of a list (a menu's current row): its surface is the elevated card even when it is
    /// [`flat`](Self::flat), until the pointer is over it.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// The corner of a row in a card that insets its content by `inset` px: the card's radius less the inset (`contentRadius`),
    /// not the button's own 8.
    pub fn inset_corner(mut self, inset: f32) -> Self {
        self.radius = Some(inset);
        self
    }

    /// As wide as the parent gives, not as wide as its content: a row of a menu.
    pub fn fill_width(mut self) -> Self {
        self.wide = true;
        self
    }
}

impl Component for DeskButton {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let enabled = use_enabled(self.enabled);
        let press = use_press();
        let takes_focus = use_takes_hand_off(&self.text);
        let on_press = self.on_press.clone();
        let key_press = self.on_press.clone();
        let down = enabled && pressing();
        let over_it = enabled && hovering();
        let toned = self.tone != ButtonTone::Quiet && enabled;

        let accent = Paint::Accent.color(&tokens);
        let danger = DeskPaint::Danger.color(&tokens);
        // `ActionButton.qml:36-38`: the fill of each tone, state by state.
        let fill_colour = match (self.tone, toned) {
            (ButtonTone::Primary, true) => {
                if down {
                    qt_darker(accent, 1.15)
                } else if over_it {
                    qt_lighter(accent, 1.1)
                } else {
                    accent
                }
            }
            (ButtonTone::Danger, true) => {
                let alpha = if down {
                    0.3
                } else if over_it {
                    0.26
                } else {
                    0.2
                };
                danger.with_af32(alpha)
            }
            _ if down => DeskPaint::Pressed.color(&tokens),
            _ if over_it => DeskPaint::Hover.color(&tokens),
            _ if self.selected => DeskPaint::Elevated.color(&tokens),
            _ if self.flat => Paint::Transparent.color(&tokens),
            _ => DeskPaint::Elevated.color(&tokens),
        };
        let ink = if !enabled {
            DeskPaint::Muted.color(&tokens)
        } else {
            match self.tone {
                // `Theme.accent` darkened 4.5 times, as `ActionButton.qml` has it.
                ButtonTone::Primary => qt_darker(accent, 4.5),
                ButtonTone::Danger => DeskPaint::DangerInk.color(&tokens),
                ButtonTone::Quiet => DeskPaint::Text.color(&tokens),
            }
        };
        let glyph = |name: &String| {
            symbolic_icon(name.clone())
                .size(IconSize::Control)
                .colour(ink)
                .into_element()
        };

        // The label wraps only when it does not fit: it is measured as the button's own label is drawn.
        let glyph_room = [&self.icon, &self.trailing_icon]
            .into_iter()
            .flatten()
            .count() as f32
            * (IconSize::Control.px() + S2.px());
        let wrapped = self.wrap_to.filter(|max| {
            text_width(&self.text, DESK_TEXT) + glyph_room + 2.0 * self.padding.px() > *max
        });
        let label_room = wrapped.map(|max| (max - 2.0 * self.padding.px() - glyph_room).max(0.0));
        let content = rect()
            .tw(&tokens, &[flex_row(), items(Align::Center), gap(S2)])
            .maybe(wrapped.is_some(), |content| {
                // `ActionButton.qml:60-61`: the text is 8 px from the top and bottom, and the button 36 px at the least.
                content.tw(
                    &tokens,
                    &[min_h(Dim::Control), py(S2), justify(Align::Center)],
                )
            })
            .maybe_child(self.icon.as_ref().map(glyph))
            .child(match label_room {
                Some(room) => DESK_TEXT
                    .paragraph_filled(&tokens, self.text.clone(), ink)
                    .text_align(TextAlign::Center)
                    .width(Size::px(room))
                    .into_element(),
                None => DESK_TEXT
                    .label_filled(&tokens, self.text.clone(), ink)
                    .max_lines(1)
                    .into_element(),
            })
            .maybe_child(self.trailing_icon.as_ref().map(glyph));

        // `ActionButton.qml:37` draws the ring while the button has active focus, whatever gave it focus: a Tab, a click, or
        // `forceActiveFocus()` (the dialogs' default button, which has it on the first frame). It is not `visualFocus`, so a
        // pointer focus draws it too; the window's keyboard modality, which `focus()` folds in, does not hide it.
        let ring = if focus().is_focused() {
            Focus::Keyboard
        } else {
            Focus::Not
        };
        rect()
            .component("DeskButton")
            .a11y_id(a11y_id)
            .a11y_focusable(enabled)
            .a11y_enabled(enabled)
            .a11y_auto_focus((takes_focus || self.auto_focus) && enabled)
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(self.name.clone().unwrap_or_else(|| self.text.clone()))
            // `ActionButton.qml:28-29`: at least 36 px wide, 12 px of padding, 36 px high.
            .maybe(wrapped.is_none(), |button| match self.height {
                Some(height) => button.height(Size::px(height)),
                None => button.tw(
                    &tokens,
                    &[h(if self.compact {
                        Dim::Box7
                    } else if self.short {
                        Dim::Box8
                    } else {
                        Dim::Control
                    })],
                ),
            })
            .maybe(wrapped.is_some(), |button| {
                button.width(Size::px(self.wrap_to.unwrap_or_default()))
            })
            .tw(
                &tokens,
                &[
                    flex_row(),
                    min_w(Dim::Control),
                    px(self.padding),
                    items(Align::Center),
                    justify(if self.align_left {
                        Align::Start
                    } else {
                        Align::Center
                    }),
                    rounded(if self.compact {
                        Radius::Tab
                    } else {
                        Radius::Inner
                    }),
                    fill(fill_colour),
                ],
            )
            .maybe(enabled, |button| {
                button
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
                            on_press.call(());
                            a11y_id.request_focus();
                        }
                    })
                    .on_key_down(move |event: Event<KeyboardEventData>| {
                        if is_activation_key(&event.key) {
                            event.stop_propagation();
                            key_press.call(());
                        }
                    })
            })
            .maybe(self.radius.is_some(), |button| {
                button.tw(
                    &tokens,
                    &[rounded_by(
                        Radius::Overlay,
                        -self.radius.unwrap_or_default(),
                    )],
                )
            })
            .maybe(self.wide, |button| button.tw(&tokens, &[w_full()]))
            // ui-lint: allow(a width measured at run time by the card that holds the button)
            .maybe(self.width.is_some(), |button| {
                button.width(Size::px(self.width.unwrap_or_default()))
            })
            .child(content)
            .focusable_inside(ring)
    }
}

/// The shell's switch (`ControlSwitch.qml`): a 36 x 20 pill, the accent when on and an opaque
/// track with an edge that reads 3:1 on a popup when off, with a 16 px thumb that widens to
/// 18 while pressed. See [`Switch::desktop`].
pub fn control_switch(on: bool, on_toggle: impl Into<EventHandler<bool>>) -> Switch {
    crate::controls::switch(on, on_toggle).desktop()
}

/// The shell's segmented rail (`SegmentedControl.qml`): `(key, label)` options, the one named
/// `selected` raised. See [`Segmented::desktop`].
pub fn segment_rail(
    options: Vec<(String, String)>,
    selected: &str,
    on_select: impl Into<EventHandler<String>>,
) -> Segmented {
    crate::controls::segmented(options, selected, on_select).desktop()
}
