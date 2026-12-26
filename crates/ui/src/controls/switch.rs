//! The switch: `ControlSwitch.qml`. A 36 x 20 pill, accent when on and
//! elevated with a 1 px outline when off, with a 16 px thumb inset 2 px. The desktop skin
//! ([`Switch::desktop`]) is the shell's: an opaque off track with an edge that reads 3:1
//! on a popup, a state layer of white at 8 % under the pointer and black at 16 % while
//! pressed, no thumb shadow, and a 1 px text-coloured edge for keyboard focus.

use accesskit::Toggled;
use freya::animation::*;
use freya::prelude::*;

use crate::a11y::{Semantics, label_from_field, use_field_label};

use super::press::{hit_area, use_press};
use crate::component::{ComponentName, Prop, Published, prop_override};
use crate::motion::Focusable;
use crate::style::*;
use crate::surface::{is_activation_key, use_enabled, use_tokens};

const THUMB_INSET: f32 = 2.0;
/// Thumb travel eases over 100 ms and its width over 80 ms.
const TRAVEL_MS: u64 = 100;
const WIDTH_MS: u64 = 80;

/// A 36 x 20 switch. The thumb is white when on and the text colour when
/// off ([`thumb_paint`]).
#[derive(PartialEq)]
pub struct Switch {
    on: bool,
    enabled: bool,
    on_toggle: EventHandler<bool>,
    semantics: Option<Semantics>,
    desktop: bool,
}

pub fn switch(on: bool, on_toggle: impl Into<EventHandler<bool>>) -> Switch {
    Switch {
        on,
        enabled: true,
        on_toggle: on_toggle.into(),
        semantics: None,
        desktop: false,
    }
}

impl Switch {
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Says more than the row's title and subtitle, which name a switch in a
    /// row: a label of its own for a switch outside one, a hint.
    pub fn semantics(mut self, semantics: Semantics) -> Self {
        self.semantics = Some(semantics);
        self
    }

    /// Draw the shell's look: see the module docs. [`crate::desktop::control_switch`].
    pub fn desktop(mut self) -> Self {
        self.desktop = true;
        self
    }
}

/// The paint of the thumb. Off it is the text colour, the one thing on the neutral track that
/// reads against it in both schemes. On it is the knob's white, the slider's thumb on the same
/// accent fill and the one `ControlSwitch.qml` draws: not `OnAccent`, which is an ink for text and
/// is a different colour for every accent (a dark navy on the blue of the dark scheme, next to an
/// off thumb that is white), so the thumb looked like two objects as it travelled. A soft knob
/// shadow (below) keeps it apart from a mid-tone track the white only reaches 2.3:1 on.
pub(crate) fn thumb_paint(on: bool) -> Paint {
    if on { Paint::Knob } else { Paint::Text }
}

impl Component for Switch {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        // The inspector can set the switch live; the app's own value is what
        // the published call shows.
        let on = prop_override(a11y_id, "on")
            .map(|value| value == "true")
            .unwrap_or(self.on);
        let on_toggle = self.on_toggle.clone();
        let enabled = use_enabled(self.enabled);
        let press = use_press();
        let field = use_field_label();
        let semantics = self.semantics.clone();

        let desktop = self.desktop;
        let track = if on {
            Paint::Accent
        } else if desktop {
            Paint::Desk(DeskPaint::SwitchOffTrack)
        } else {
            Paint::Control
        };
        let thumb = if desktop && !on {
            Paint::Desk(DeskPaint::Text)
        } else {
            thumb_paint(on)
        };
        let keyboard = focus() == Focus::Keyboard;
        // The edge: the app's outline when off; the shell's off edge when off and a text edge
        // while the keyboard is on it (`ControlSwitch.qml:20-21`).
        let edge = if desktop && keyboard {
            Some(Line::Edge(Paint::Desk(DeskPaint::Text)))
        } else if !on {
            Some(if desktop {
                Line::Edge(Paint::Desk(DeskPaint::SwitchOffOutline))
            } else {
                Line::Outline
            })
        } else {
            None
        };
        let pressed = enabled && pressing();
        let thumb_width = if pressed {
            Dim::SwitchThumbPressed.px()
        } else {
            Dim::SwitchThumb.px()
        };
        let travel_end = Dim::SwitchWidth.px() - THUMB_INSET - thumb_width;
        let travel_start = THUMB_INSET;
        let travel = if on { travel_end } else { travel_start };

        // Tweens, not transitions: a switch mounts at rest, and a page of
        // them mounts without starting an animation for each thumb.
        let thumb_x = crate::motion::use_tween_with(
            travel,
            travel,
            tokens.motion(TRAVEL_MS),
            Function::Cubic,
        );
        let thumb_w = crate::motion::use_tween_with(
            thumb_width,
            thumb_width,
            tokens.motion(WIDTH_MS),
            Function::Cubic,
        );

        let face = rect()
            .component("Switch")
            .published(|| Published::call("switch").arg(Prop::flag("on", self.on).live()))
            .a11y_id(a11y_id)
            .a11y_focusable(enabled)
            .a11y_enabled(enabled)
            .a11y_role(AccessibilityRole::Switch)
            .a11y_builder(move |builder| {
                builder.set_toggled(Toggled::from(on));
                if let Some(semantics) = &semantics {
                    semantics.apply(builder);
                }
                label_from_field(builder, field.as_ref());
            })
            .tw(
                &tokens,
                &[
                    w(Dim::SwitchWidth),
                    h(Dim::SwitchHeight),
                    rounded(Radius::Pill),
                    bg(track),
                ],
            )
            .maybe(edge.is_some(), |element| {
                element.tw(&tokens, &[border(edge.unwrap_or(Line::Outline))])
            })
            .maybe(!enabled, |element| element.opacity(DISABLED_OPACITY))
            // At compact density the hit area reads the hover (see `hit_area`): the
            // switch's own box ends at its face, so a pointer in the ring never reaches it.
            .maybe(enabled && !is_compact(), |element| {
                element
                    .on_pointer_over(move |_| hovering.set(true))
                    .on_pointer_out(move |_| {
                        hovering.set(false);
                        pressing.set_if_modified(false);
                    })
            })
            .maybe(enabled, |element| {
                element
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
                    .on_press({
                        let on_toggle = on_toggle.clone();
                        move |event: Event<PressEventData>| {
                            event.stop_propagation();
                            if !press.tap(&event) {
                                return;
                            }
                            on_toggle.call(!on);
                            a11y_id.request_focus();
                        }
                    })
                    .on_key_down(move |event: Event<KeyboardEventData>| {
                        // `ControlSwitch.qml` is a Qt Quick Switch: Space flips it and Return goes on to the page, whose primary
                        // action it is (the installer's Summary has the consent switch focused after a click). An app's switch
                        // takes Enter too.
                        let flips = if desktop {
                            matches!(&event.key, Key::Character(text) if text == " ")
                        } else {
                            is_activation_key(&event.key)
                        };
                        if flips {
                            event.stop_propagation();
                            on_toggle.call(!on);
                        }
                    })
            })
            .child(rect().expanded().tw(
                &tokens,
                &[
                    rounded(Radius::Pill),
                    if desktop {
                        // `ControlSwitch.qml:22-33`: white at 8 % under the pointer, black at
                        // 16 % while pressed.
                        fill(if !enabled {
                            Paint::Transparent.color(&tokens)
                        } else if pressed {
                            Paint::Backdrop.color(&tokens).with_af32(0.16)
                        } else if hovering() {
                            Paint::Knob.color(&tokens).with_af32(0.08)
                        } else {
                            Paint::Transparent.color(&tokens)
                        })
                    } else {
                        surface(Paint::Transparent, enabled && hovering(), pressed, false)
                    },
                ],
            ))
            .child(
                rect()
                    .component("SwitchThumb")
                    .position(
                        Position::new_absolute()
                            .top((Dim::SwitchHeight.px() - Dim::SwitchThumb.px()) / 2.0)
                            .left(thumb_x),
                    )
                    .width(Size::px(thumb_w))
                    .tw(
                        &tokens,
                        &[h(Dim::SwitchThumb), rounded(Radius::Pill), bg(thumb)],
                    )
                    .maybe(!desktop, |thumb| {
                        thumb.tw(&tokens, &[shadow(Elevation::Knob)])
                    }),
            )
            // At compact density the painted switch is 28 px tall and a finger
            // needs 44: the hit area is widened, the drawing is not.
            .maybe_child(is_compact().then(|| {
                let face = (Dim::SwitchWidth.px(), Dim::SwitchHeight.px());
                hit_area(face, (face.0.max(TOUCH_MIN), TOUCH_MIN), hovering, pressing)
            }));
        if desktop {
            face.into_element()
        } else {
            face.focusable(focus()).into_element()
        }
    }
}
