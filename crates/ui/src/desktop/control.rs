//! The desktop's interaction surface and action button: `ControlCentreButtonSurface.qml` and
//! `ActionButton.qml`.

use freya::prelude::*;

use crate::component::ComponentName;

use super::symbolic::symbolic_icon;
use crate::controls::press::use_press;
use crate::controls::{Segmented, Switch};
use crate::focus::use_takes_hand_off;
use crate::motion::Focusable;
use crate::style::desktop::space;
use crate::style::*;
use crate::surface::{is_activation_key, over, use_enabled, use_tokens};
use crate::theme::Tokens;
use crate::typography::Ink;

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
    height: Option<f32>,
    padding: Space,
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
        height: None,
        padding: space::PAD,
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

    /// A height other than the 36 px of `ActionButton.qml`: the control centre's "Customise controls..." is 28 px
    /// (`ControlCentreOverview.qml:508`) and its battery button 32.
    pub fn height(mut self, height: f32) -> Self {
        self.height = Some(height);
        self
    }

    /// The room left and right of the content, `horizontalPadding` (12 px, `space::PAD`, by default; a button in a tighter
    /// row takes `S2`, `Theme.gap`).
    pub fn horizontal_padding(mut self, padding: Space) -> Self {
        self.padding = padding;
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
            _ if self.flat => Paint::Transparent.color(&tokens),
            _ => DeskPaint::Elevated.color(&tokens),
        };
        let ink = if !enabled {
            DeskPaint::Muted.color(&tokens)
        } else {
            match self.tone {
                // The QML's ink is the accent darkened 4.5 times, which reads on the lifted
                // dark-scheme accent. The light scheme is derived, and its accent needs the
                // palette's own on-accent ink to reach 4.5:1 (pixel-check CL-04).
                ButtonTone::Primary if tokens.scheme.is_dark() => qt_darker(accent, 4.5),
                ButtonTone::Primary => Ink::OnAccent.color(&tokens),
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

        let content = rect()
            .tw(&tokens, &[flex_row(), items(Align::Center), gap(S2)])
            .maybe_child(self.icon.as_ref().map(glyph))
            .child(
                DESK_TEXT
                    .label_filled(&tokens, self.text.clone(), ink)
                    .max_lines(1),
            )
            .maybe_child(self.trailing_icon.as_ref().map(glyph));

        rect()
            .component("DeskButton")
            .a11y_id(a11y_id)
            .a11y_focusable(enabled)
            .a11y_enabled(enabled)
            .a11y_auto_focus(takes_focus && enabled)
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(self.text.clone())
            // `ActionButton.qml:28-29`: at least 36 px wide, 12 px of padding, 36 px high. The face is a column holding
            // the row of content: a minimum width on a row is added to what is in it (the layout takes the box to
            // the minimum first and then stacks the children onto that, so a 36 px minimum made a 12 px padded button
            // 12 px wider than its label and padding), and a column takes the wider of its minimum and its content.
            .tw(
                &tokens,
                &[
                    flex_col(),
                    min_w(Dim::Control),
                    h(Dim::Control),
                    px(self.padding),
                    justify(Align::Center),
                    rounded(Radius::Inner),
                    fill(fill_colour),
                ],
            )
            .maybe(self.height.is_some(), |button| {
                button.height(Size::px(self.height.unwrap_or_default()))
            })
            .maybe(self.align_left, |button| {
                button.tw(&tokens, &[items(Align::Start)])
            })
            .maybe(!self.align_left, |button| {
                button.tw(&tokens, &[items(Align::Center)])
            })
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
            .child(content)
            .focusable_inside(focus())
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
