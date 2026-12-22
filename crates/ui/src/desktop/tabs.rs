//! The page tabs of a popup (`SystemPerformance.qml:25-83`): a row of equal, flat tabs, each a 32 px high 5 px rounded face that
//! fills with the hover colour under the pointer or the keyboard focus, a 12 px label (semibold in the text ink when it is the
//! page on show, regular and muted otherwise) and a 2 px line under the label that fades in over 120 ms when its page is chosen.

use freya::prelude::*;

use crate::component::ComponentName;
use crate::controls::press::use_press;
use crate::motion::{Focusable, use_tween_curve};
use crate::style::desktop::DeskMotion;
use crate::style::*;
use crate::surface::{is_activation_key, use_enabled, use_tokens};
use crate::typography::{Ink, TextStyle};

/// The page tabs: `(key, label)` options, the one named `selected` on show. A tab press calls `on_select` with its key.
pub fn page_tabs(
    options: Vec<(String, String)>,
    selected: &str,
    on_select: impl Into<EventHandler<String>>,
) -> PageTabs {
    PageTabs {
        options,
        selected: selected.to_owned(),
        on_select: on_select.into(),
    }
}

/// See [`page_tabs`].
#[derive(PartialEq)]
pub struct PageTabs {
    options: Vec<(String, String)>,
    selected: String,
    on_select: EventHandler<String>,
}

impl Component for PageTabs {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        rect()
            .component("PageTabs")
            .a11y_role(AccessibilityRole::TabList)
            .tw(&tokens, &[flex_row(), w_full(), grow_children()])
            .children(self.options.iter().map(|(key, label)| {
                // A flex child is the box that is a direct child of the row, so the tab sits inside one.
                rect()
                    .tw(&tokens, &[w_flex()])
                    .child(PageTab {
                        key: key.clone(),
                        label: label.clone(),
                        selected: *key == self.selected,
                        on_select: self.on_select.clone(),
                    })
                    .into_element()
            }))
    }
}

#[derive(PartialEq)]
struct PageTab {
    key: String,
    label: String,
    selected: bool,
    on_select: EventHandler<String>,
}

impl Component for PageTab {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let mut label_width = use_state(|| 0.0_f32);
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let enabled = use_enabled(true);
        let press = use_press();
        let (key, on_select) = (self.key.clone(), self.on_select.clone());
        let (key_press, key_select) = (self.key.clone(), self.on_select.clone());
        let motion = DeskMotion::Quick;
        // `Behavior on opacity` names no easing, so the line fades linearly.
        let line = use_tween_curve(
            if self.selected { 1.0 } else { 0.0 },
            motion.duration(&tokens),
            Curve::Linear,
        );
        let lit = enabled && (hovering() || focus() == Focus::Keyboard);
        let ink = if self.selected {
            Ink::Desk(DeskPaint::Text)
        } else {
            Ink::Desk(DeskPaint::Muted)
        };
        let style = DESK_CAPTION.in_ink(ink);
        let style = if self.selected {
            style.semibold()
        } else {
            style
        };
        let face = if lit {
            DeskPaint::Hover.color(&tokens)
        } else {
            Paint::Transparent.color(&tokens)
        };
        rect()
            .component("PageTab")
            .a11y_id(a11y_id)
            .a11y_focusable(enabled)
            .a11y_enabled(enabled)
            .a11y_role(AccessibilityRole::Tab)
            .a11y_alt(self.label.clone())
            .a11y_builder(|builder| builder.set_selected(self.selected))
            .tw(
                &tokens,
                &[
                    h(Dim::Box8),
                    w_full(),
                    center(),
                    rounded(Radius::Bar),
                    fill(face),
                ],
            )
            .maybe(enabled, |tab| {
                tab.on_pointer_enter(move |_| hovering.set(true))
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
                            on_select.call(key.clone());
                            a11y_id.request_focus();
                        }
                    })
                    .on_key_down(move |event: Event<KeyboardEventData>| {
                        if is_activation_key(&event.key) {
                            event.stop_propagation();
                            key_select.call(key_press.clone());
                        }
                    })
            })
            .child(
                rect()
                    .on_sized(move |event: Event<SizedEventData>| {
                        label_width.set_if_modified(event.area.width());
                    })
                    .child(style.label(&tokens, self.label.clone()).max_lines(1)),
            )
            .child(
                rect()
                    .position(Position::new_absolute().bottom(0.0).left(0.0))
                    .width(Size::fill())
                    .tw(&tokens, &[flex_row(), justify(Align::Center)])
                    .child(
                        // A line as wide as the label it underlines, which is measured at run time.
                        rect()
                            .width(Size::px(label_width()))
                            .tw(
                                &tokens,
                                &[
                                    h(Dim::Indicator),
                                    rounded(Radius::Pill),
                                    fill(DeskPaint::Text.color(&tokens)),
                                ],
                            )
                            .opacity(line),
                    ),
            )
            .focusable_inside(focus())
    }
}
