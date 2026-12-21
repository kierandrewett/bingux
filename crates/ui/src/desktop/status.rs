//! The marks of the top bar that tell something and are not buttons: the status indicator of the
//! controls pill, the notification badge, and the recording and privacy indicators.
//!
//! - [`status_indicator`] (`StatusIndicator.qml`) is a 24 px slot with a 16 px glyph. Its width
//!   grows from 0 to 28 px (the slot and the 4 px gap after it) while it fades and slides in 4 px,
//!   in 180 ms out cubic, and it shrinks the same way when it goes, so the icons beside it move
//!   smoothly. A slot that is not available stays but is drawn at 40 %.
//! - [`notification_badge`] (`NotificationIndicator.qml`) is the accent circle with the unread
//!   count rolling in it. [`NotificationBadge::pulse`] plays the archive pulse: an echo circle
//!   that grows to 2.4 times its size while it fades, and the badge swelling to 1.15 and back.
//! - [`activity_indicator`] (`ActivityIndicator.qml`) is the recording, screen sharing, camera,
//!   microphone and location mark: a 32 px target with a 26 px face filled in the activity colour,
//!   or only the glyph in that colour.

use freya::prelude::*;

use crate::component::ComponentName;

use super::count::animated_count;
use super::symbolic::symbolic_icon;
use super::tooltip::AnchorRect;
use crate::controls::press::use_press;
use crate::controls::text_width;
use crate::motion::{use_tween_curve, use_tween_with};
use crate::style::desktop::space;
use crate::style::*;
use crate::surface::{is_activation_key, use_tokens};
use crate::typography::{Ink, TextStyle};

/// A slot of the controls pill (`StatusIndicator.qml`): `icon` in a 24 px slot that is `shown`
/// or not, and a gap of 4 px after it that goes with it.
pub fn status_indicator(icon: impl Into<String>, label: impl Into<String>) -> StatusIndicator {
    StatusIndicator {
        icon: icon.into(),
        label: label.into(),
        shown: true,
        available: true,
    }
}

/// See [`status_indicator`].
#[derive(Clone, PartialEq)]
pub struct StatusIndicator {
    icon: String,
    label: String,
    shown: bool,
    available: bool,
}

impl StatusIndicator {
    /// Whether the slot is open. A slot that closes shrinks and fades out, keeping `icon`
    /// (the caller keeps the last icon name it had, as `retainedIcon` does).
    pub fn shown(mut self, shown: bool) -> Self {
        self.shown = shown;
        self
    }

    /// False when a restricted session keeps the slot but disables it: it is drawn at 40 %.
    pub fn available(mut self, available: bool) -> Self {
        self.available = available;
        self
    }
}

/// The side of the slot and the gap after it (`StatusIndicator.qml`: `slotSize`, `spaceSmall`).
const SLOT: f32 = 24.0;
const SLOT_GAP: f32 = 4.0;

impl Component for StatusIndicator {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let motion = DeskMotion::StatusIndicator;
        let reveal = use_tween_curve(
            if self.shown { 1.0 } else { 0.0 },
            motion.duration(&tokens),
            motion.curve(),
        );
        let ink = if self.available { 1.0 } else { 0.4 };
        let slot = rect()
            .width(Size::px(SLOT))
            .height(Size::px(SLOT))
            .offset_x(SLOT_GAP * (1.0 - reveal))
            .opacity(reveal * ink)
            .tw(&tokens, &[center()])
            .child(symbolic_icon(self.icon.clone()).size(IconSize::Control));
        rect()
            .component("StatusIndicator")
            .a11y_role(AccessibilityRole::Label)
            .a11y_alt(self.label.clone())
            .width(Size::px((SLOT + SLOT_GAP) * reveal))
            .height(Size::px(SLOT))
            .tw(&tokens, &[clip()])
            .maybe(reveal <= 0.0, |element| element.width(Size::px(0.0)))
            .child(slot)
    }
}

/// The unread count of the bell: the accent circle at least 20 px wide, `count` rolling in it,
/// `99+` over 99 (`NotificationIndicator.qml`).
pub fn notification_badge(count: i64) -> NotificationBadge {
    NotificationBadge { count, pulse: 0 }
}

/// See [`notification_badge`].
#[derive(Clone, PartialEq)]
pub struct NotificationBadge {
    count: i64,
    pulse: u64,
}

impl NotificationBadge {
    /// Plays the archive pulse whenever this number changes (`playArchive`). It is skipped
    /// under reduced motion and while the count is 0.
    pub fn pulse(mut self, pulse: u64) -> Self {
        self.pulse = pulse;
        self
    }
}

/// The badge's height, and the width a count's text adds to it (`NotificationIndicator.qml`).
const BADGE: f32 = 20.0;
const BADGE_PAD: f32 = 8.0;

impl Component for NotificationBadge {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let started = use_state(|| self.pulse);
        let mut started = started;
        let mut phase = use_state(|| 1.0_f32);
        // The pulse is a short clock, 0 to 1 over 300 ms, that the echo and the swell read.
        let clock = use_tween_with(
            1.0,
            phase(),
            if tokens.reduced_motion { 0 } else { 300 },
            Curve::Linear.function(),
        );
        let pulse = self.pulse;
        let count = self.count;
        let reduced = tokens.reduced_motion;
        use_side_effect_with_deps(&pulse, move |&pulse: &u64| {
            if pulse != *started.peek() {
                started.set(pulse);
                if !reduced && count > 0 {
                    // Restart: drop the clock to 0 and let it run to 1 again.
                    phase.set(0.0);
                    phase.set(1.0);
                }
            }
        });
        let style = TextStyle {
            size: TextSize::Dense,
            ink: Ink::Desk(DeskPaint::Background),
            ..DESK_TEXT_STRONG
        };
        let label = if self.count > 99 {
            "99+".to_owned()
        } else {
            self.count.max(0).to_string()
        };
        let width = BADGE.max(text_width(&label, style) + BADGE_PAD);
        let pulsing = clock < 1.0;
        // The echo grows 1 to 2.4 and fades 0.75 to 0 along out cubic; the badge swells 1 to 1.15
        // over the first third and returns over the rest (100 and 200 ms).
        let eased = Curve::OutCubic.at(clock);
        let echo_scale = 1.0 + 1.4 * eased;
        let echo_opacity = 0.75 * (1.0 - eased);
        let swell = if clock < 1.0 / 3.0 {
            1.0 + 0.15 * Curve::OutCubic.at(clock * 3.0)
        } else {
            1.15 - 0.15 * Curve::OutCubic.at((clock - 1.0 / 3.0) * 1.5)
        };
        let circle = |scale: f32, opacity: f32| {
            rect()
                .width(Size::px(width))
                .height(Size::px(BADGE))
                .scale(scale)
                .opacity(opacity)
                .tw(&tokens, &[center(), bg(Paint::Accent)])
                // ui-lint: allow(the badge is a circle of half its height, which is not a token radius)
                .corner_radius(BADGE / 2.0)
        };
        rect()
            .component("NotificationBadge")
            .a11y_role(AccessibilityRole::Label)
            .a11y_alt(crate::tr!("ui-desk-notification-count", count = self.count))
            .width(Size::px(width))
            .height(Size::px(BADGE))
            .maybe_child(pulsing.then(|| {
                circle(echo_scale, echo_opacity)
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .child(style.label(&tokens, label.clone()))
            }))
            .child(
                circle(if pulsing { swell } else { 1.0 }, 1.0)
                    .child(animated_count(self.count).style(style)),
            )
    }
}

/// What an activity indicator shows (`ActivityIndicator.qml`).
pub fn activity_indicator(label: impl Into<String>) -> ActivityIndicator {
    ActivityIndicator {
        label: label.into(),
        icon: None,
        trailing: None,
        tooltip: String::new(),
        colour: DeskPaint::PrivacyIndicator,
        filled: false,
        interactive: false,
        on_press: None,
        on_hover: None,
    }
}

/// See [`activity_indicator`].
#[derive(PartialEq)]
pub struct ActivityIndicator {
    label: String,
    icon: Option<String>,
    trailing: Option<String>,
    tooltip: String,
    colour: DeskPaint,
    filled: bool,
    interactive: bool,
    on_press: Option<EventHandler<()>>,
    on_hover: Option<EventHandler<Option<AnchorRect>>>,
}

impl ActivityIndicator {
    /// The leading glyph, 16 px.
    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// The glyph after the label.
    pub fn trailing_icon(mut self, icon: impl Into<String>) -> Self {
        self.trailing = Some(icon.into());
        self
    }

    /// What it says, for assistive technology (the tooltip's text).
    pub fn tooltip(mut self, text: impl Into<String>) -> Self {
        self.tooltip = text.into();
        self
    }

    /// The activity colour: [`DeskPaint::RecordingIndicator`], [`DeskPaint::PrivacyIndicator`]
    /// or [`DeskPaint::SavingIndicator`].
    pub fn colour(mut self, colour: DeskPaint) -> Self {
        self.colour = colour;
        self
    }

    /// A filled face in the activity colour, with the text colour for its content; without,
    /// the content takes the activity colour and there is no face.
    pub fn filled(mut self, filled: bool) -> Self {
        self.filled = filled;
        self
    }

    /// Lights under the pointer and runs `on_press` when clicked or activated by Return or Space.
    pub fn on_press(mut self, on_press: impl Into<EventHandler<()>>) -> Self {
        self.interactive = true;
        self.on_press = Some(on_press.into());
        self
    }

    /// Told where the indicator is when the pointer arrives, and `None` when it leaves.
    pub fn on_hover(mut self, on_hover: impl Into<EventHandler<Option<AnchorRect>>>) -> Self {
        self.on_hover = Some(on_hover.into());
        self
    }
}

impl Component for ActivityIndicator {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let mut area = use_state(Area::default);
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let press = use_press();
        let hover_in = self.on_hover.clone();
        let hover_out = self.on_hover.clone();
        let on_press = self.on_press.clone();
        let key_press = self.on_press.clone();
        let activity = self.colour.color(&tokens);
        let content_ink = if self.filled {
            Ink::Desk(DeskPaint::Text)
        } else {
            Ink::Desk(self.colour)
        };
        let glyph = |name: &String| {
            symbolic_icon(name.clone())
                .size(IconSize::Control)
                .paint(Paint::Desk(if self.filled {
                    DeskPaint::Text
                } else {
                    self.colour
                }))
        };
        let style = TextStyle {
            size: TextSize::Dense,
            tabular: true,
            ink: content_ink,
            ..DESK_TEXT_STRONG
        };
        let shadow = DeskPaint::ContentShadow.color(&tokens);
        let row = rect()
            .tw(&tokens, &[flex_row(), items(Align::Center), gap(S1)])
            .maybe(shadow.a() > 0, |row| {
                row.text_shadow(TextShadow::new(
                    shadow,
                    (CONTENT_SHADOW.x, CONTENT_SHADOW.y),
                    f64::from(CONTENT_SHADOW.blur / 3.0),
                ))
            })
            .maybe_child(self.icon.as_ref().map(|name| glyph(name).into_element()))
            .maybe_child(
                (!self.label.is_empty())
                    .then(|| style.label(&tokens, self.label.clone()).into_element()),
            )
            .maybe_child(
                self.trailing
                    .as_ref()
                    .map(|name| glyph(name).into_element()),
            );
        // `ActivityIndicator.qml:41-47`: the face is inset 3 px and rounded by 5; the hover layer
        // is white at 12.5 % and the press layer black at 19 %, and focus is a 1 px ring in the text colour.
        let layer = if pressing() && self.interactive {
            // ui-lint: allow(the hover layer is white at 12.5 %, a layer no paint names (ActivityIndicator.qml))
            Some(Color::from_argb(0x30, 0, 0, 0))
        } else if hovering() && self.interactive {
            // ui-lint: allow(the press layer is black at 19 %, a layer no paint names (ActivityIndicator.qml))
            Some(Color::from_argb(0x20, 255, 255, 255))
        } else {
            None
        };
        let face = rect()
            .tw(
                &tokens,
                &[
                    h_full(),
                    center(),
                    px(space::ACTIVITY_PAD),
                    rounded(Radius::Bar),
                ],
            )
            // ui-lint: allow(the face is filled in the indicator's own colour or not at all)
            .background(if self.filled {
                activity
            } else {
                Paint::Transparent.color(&tokens)
            })
            .maybe(focus() == Focus::Keyboard && self.interactive, |face| {
                // ui-lint: allow(the focus ring is one inner pixel all round in the text colour)
                face.border(
                    Border::new()
                        // ui-lint: allow(the focus ring is one inner pixel all round in the text colour)
                        .width(BorderWidth {
                            top: 1.0,
                            right: 1.0,
                            bottom: 1.0,
                            left: 1.0,
                        })
                        .alignment(BorderAlignment::Inner)
                        .fill(DeskPaint::Text.color(&tokens)),
                )
            })
            .child(
                rect()
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .width(Size::fill())
                    .height(Size::fill())
                    // ui-lint: allow(the layer fills the face and takes its radius)
                    .corner_radius(Radius::Bar.px())
                    // ui-lint: allow(the layer is the hover or press colour or nothing)
                    .background(layer.unwrap_or(Color::TRANSPARENT)),
            )
            .child(row);
        rect()
            .component("ActivityIndicator")
            .a11y_id(a11y_id)
            .a11y_focusable(self.interactive)
            .a11y_role(if self.interactive {
                AccessibilityRole::Button
            } else {
                AccessibilityRole::Label
            })
            .a11y_alt(self.tooltip.clone())
            .tw(&tokens, &[h(Dim::Box8), p(space::BAR_INSET)])
            .on_sized(move |event: Event<SizedEventData>| area.set_if_modified(event.area))
            .on_pointer_enter(move |_| {
                hovering.set(true);
                if let Some(on_hover) = &hover_in {
                    on_hover.call(Some(AnchorRect::of(&area.peek())));
                }
            })
            .on_pointer_leave(move |_| {
                hovering.set(false);
                pressing.set_if_modified(false);
                if let Some(on_hover) = &hover_out {
                    on_hover.call(None);
                }
            })
            .maybe(self.interactive, |element| {
                element
                    .on_pointer_down(move |event: Event<PointerEventData>| {
                        if event.data().is_primary() {
                            event.stop_propagation();
                            pressing.set(true);
                            press.begin(&event, None);
                        }
                    })
                    .on_global_pointer_up(move |_| {
                        press.release();
                        pressing.set_if_modified(false);
                    })
                    .on_press(move |event: Event<PressEventData>| {
                        event.stop_propagation();
                        if press.tap(&event)
                            && let Some(on_press) = &on_press
                        {
                            on_press.call(());
                        }
                    })
                    .on_key_down(move |event: Event<KeyboardEventData>| {
                        if is_activation_key(&event.key)
                            && let Some(on_press) = &key_press
                        {
                            event.stop_propagation();
                            on_press.call(());
                        }
                    })
            })
            .child(face)
    }
}

/// The width an activity indicator takes: its content and the 12 px of padding each side. For a
/// bar that lays out its controls before it draws them.
pub fn activity_indicator_width(label: &str, icons: usize) -> f32 {
    let style = TextStyle {
        size: TextSize::Dense,
        tabular: true,
        ..DESK_TEXT_STRONG
    };
    let text = if label.is_empty() {
        0.0
    } else {
        text_width(label, style)
    };
    let parts = icons + usize::from(!label.is_empty());
    let gaps = parts.saturating_sub(1) as f32 * S1.fixed_px();
    text + icons as f32 * IconSize::Control.px() + gaps + 2.0 * space::ACTIVITY_PAD.fixed_px()
}
