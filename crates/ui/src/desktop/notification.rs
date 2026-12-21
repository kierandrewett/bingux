//! The notification card and the history list: `NotificationStack.qml`'s delegate, its group toggle and the
//! empty state and "Clear all" of `NotificationHistoryPopup.qml`.
//!
//! A card is 384 px wide: a 32 px application icon at the top left, and to its right a column of the header (the
//! application name, the expiry ring, the time, and a close button that replaces the time while the pointer is over the
//! card), the summary (two lines), the body (three lines, thirty when its group is expanded), a picture and the action
//! buttons. A small picture sits at the right edge under the header. The card is filled with the popup surface and has a
//! 16 px corner.
//!
//! [`notification_card`] draws one card and holds only the pointer state: what it shows, and what a click, a swipe or a
//! button does, come from the caller. [`notification_history`] lays groups of cards out as the history centre does: a
//! single card, a collapsed stack (the head card with up to three cards peeking out under it) or an expanded group on a
//! backdrop, and under them the "Clear all" button, or "No notifications" when there are none.
//!
//! Differences from the QML are listed in `design/surfaces/notifications.md`: the stack's drag-to-reveal of the next card
//! is not ported.

use bytes::Bytes;
use freya::prelude::*;

use super::control::desk_button;
use super::popup::ChromeDraw;
use super::symbolic::symbolic_icon;
use crate::app_icon::app_icon;
use crate::component::ComponentName;
use crate::controls::press::use_press;
use crate::style::desktop::space;
use crate::style::*;
use crate::surface::{is_activation_key, use_tokens};
use crate::typography::TextStyle;

/// A card's width, `Theme.notificationWidth`.
pub const CARD_WIDTH: f32 = 384.0;
/// `Theme.notificationPadding`.
const PAD: f32 = 16.0;
/// The application icon's side.
const ICON: f32 = 32.0;
/// `Theme.notificationHeaderHeight`.
const HEADER: f32 = 32.0;
/// `Theme.notificationSpacing`.
const SPACING: f32 = 4.0;
/// The side of a small picture.
const SMALL_IMAGE: f32 = 40.0;
/// The tallest a large picture grows.
const LARGE_IMAGE_MAX: f32 = 240.0;
/// How far the next card of a collapsed stack peeks out, and how far in it is drawn, per step.
const STACK_DOWN: f32 = 8.0;
const STACK_IN: f32 = 6.0;
/// How many cards of a collapsed stack are drawn.
const STACK_CARDS: usize = 4;
/// The gap between cards and between groups.
const GAP: f32 = 8.0;
/// The room round the cards of an expanded group, in its backdrop.
const GROUP_PAD: f32 = 6.0;
/// How far a swipe moves a card before it dismisses (`Theme.notificationDismissDistance`).
pub const DISMISS_DISTANCE: f32 = 48.0;
/// How far a pointer moves before a press is a swipe (`Theme.spaceSmall`).
const SWIPE_THRESHOLD: f32 = 4.0;

/// The icon an action carries, by its key (`NotificationStack.qml`).
fn action_icon(key: &str) -> Option<&'static str> {
    match key {
        "copy" => Some("edit-copy-symbolic"),
        "save" => Some("document-save-symbolic"),
        "discard" => Some("user-trash-symbolic"),
        _ => None,
    }
}

/// One button of a notification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardAction {
    /// What the sender calls it.
    pub key: String,
    /// The text on the button.
    pub label: String,
}

/// What a card shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CardData {
    /// The application's name, or what stands in for it.
    pub app_name: String,
    /// An icon name or the absolute path of an image.
    pub icon: String,
    /// The first line; empty shows "Notification".
    pub summary: String,
    /// Plain text under the summary.
    pub body: String,
    /// When it arrived, as written on the card (`HH:mm`).
    pub time: String,
    /// The same for a screen reader.
    pub time_spoken: String,
    /// The path of a picture file.
    pub image: Option<String>,
    /// The picture is drawn wide, under the text, instead of small at the side.
    pub large_image: bool,
    /// The buttons, in the sender's order, without the default action.
    pub actions: Vec<CardAction>,
    /// Whether a click on the card does something (the sender's default action or a window of the application): the card
    /// shows hover and press feedback only then.
    pub clickable: bool,
}

/// The toggle of a group: its count and whether it is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GroupToggle {
    /// How many cards the group has.
    pub count: usize,
    /// Whether it shows all of them.
    pub expanded: bool,
}

/// What a swipe reports.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Swipe {
    /// The card should be `offset` px to the right of its place, following the pointer.
    Moved(f32),
    /// The pointer was released after a swipe.
    Released,
}

/// How a card is filled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardFill {
    /// The popup surface with its alpha: a card behind the head of a stack.
    Translucent,
    /// Opaque: the head card and a card of an expanded group.
    Opaque,
}

/// `rect` rounded by `radius` with a 1 px line of `inner` just inside its edge and one of `outer` just outside.
fn outlined_frame(rect: Rect, radius: f32, inner: Color, outer: Option<Color>) -> Rect {
    let stroke = |alignment: BorderAlignment, colour: Color| {
        Border::new()
            .width(BorderWidth {
                top: 1.0,
                right: 1.0,
                bottom: 1.0,
                left: 1.0,
            })
            .alignment(alignment)
            .fill(colour)
    };
    let rect = rect.corner_radius(radius).border(stroke(BorderAlignment::Inner, inner));
    match outer {
        Some(outer) => rect.border(stroke(BorderAlignment::Outer, outer)),
        None => rect,
    }
}

/// A card for `data`.
pub fn notification_card(data: CardData) -> NotificationCard {
    NotificationCard {
        data,
        width: CARD_WIDTH,
        draw: ChromeDraw::Tree,
        fill: CardFill::Opaque,
        history: false,
        expiry: None,
        expanded: false,
        group: None,
        offset: 0.0,
        on_activate: None,
        on_dismiss: None,
        on_action: None,
        on_toggle: None,
        on_hover: None,
        on_swipe: None,
    }
}

/// See [`notification_card`].
#[derive(PartialEq)]
pub struct NotificationCard {
    data: CardData,
    width: f32,
    draw: ChromeDraw,
    fill: CardFill,
    history: bool,
    expiry: Option<f32>,
    expanded: bool,
    group: Option<GroupToggle>,
    offset: f32,
    on_activate: Option<EventHandler<()>>,
    on_dismiss: Option<EventHandler<()>>,
    on_action: Option<EventHandler<String>>,
    on_toggle: Option<EventHandler<()>>,
    on_hover: Option<EventHandler<bool>>,
    on_swipe: Option<EventHandler<Swipe>>,
}

impl NotificationCard {
    /// The card's width: 384 by default; an expanded group's are 12 px narrower.
    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// Who draws the corners and the outlines: the tree, or the host as node effects.
    pub fn draw(mut self, draw: ChromeDraw) -> Self {
        self.draw = draw;
        self
    }

    pub fn fill(mut self, fill: CardFill) -> Self {
        self.fill = fill;
        self
    }

    /// A card of the history: it has no expiry ring.
    pub fn history(mut self, history: bool) -> Self {
        self.history = history;
        self
    }

    /// How much of the toast's time has gone, 0 to 1; `None` for a toast that stays.
    pub fn expiry(mut self, elapsed: Option<f32>) -> Self {
        self.expiry = elapsed;
        self
    }

    /// The body shows up to thirty lines instead of three.
    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = expanded;
        self
    }

    /// The group's toggle at the bottom of the card.
    pub fn group(mut self, group: Option<GroupToggle>) -> Self {
        self.group = group;
        self
    }

    /// How far the card is swiped, so the pointer's drag is measured from it.
    pub fn offset(mut self, offset: f32) -> Self {
        self.offset = offset;
        self
    }

    pub fn on_activate(mut self, handler: impl Into<EventHandler<()>>) -> Self {
        self.on_activate = Some(handler.into());
        self
    }

    pub fn on_dismiss(mut self, handler: impl Into<EventHandler<()>>) -> Self {
        self.on_dismiss = Some(handler.into());
        self
    }

    pub fn on_action(mut self, handler: impl Into<EventHandler<String>>) -> Self {
        self.on_action = Some(handler.into());
        self
    }

    pub fn on_toggle(mut self, handler: impl Into<EventHandler<()>>) -> Self {
        self.on_toggle = Some(handler.into());
        self
    }

    /// Told when the pointer enters and leaves the card, which pauses a toast's timer.
    pub fn on_hover(mut self, handler: impl Into<EventHandler<bool>>) -> Self {
        self.on_hover = Some(handler.into());
        self
    }

    /// Told of a swipe to the right. Without it the card cannot be swiped.
    pub fn on_swipe(mut self, handler: impl Into<EventHandler<Swipe>>) -> Self {
        self.on_swipe = Some(handler.into());
        self
    }
}

/// The ring of a toast's remaining time as an SVG: a track and an arc from twelve o'clock, clockwise.
fn ring_svg(elapsed: f32, track: Color, arc: Color) -> String {
    let hex = |c: Color| format!("rgb({},{},{})", c.r(), c.g(), c.b());
    let alpha = |c: Color| f32::from(c.a()) / 255.0;
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"16\" height=\"16\" viewBox=\"0 0 16 16\">\
         <circle cx=\"8\" cy=\"8\" r=\"6\" fill=\"none\" stroke=\"{}\" stroke-opacity=\"{}\" stroke-width=\"2\"/>",
        hex(track),
        alpha(track)
    );
    let elapsed = elapsed.clamp(0.0, 1.0);
    if elapsed >= 0.999 {
        svg.push_str(&format!(
            "<circle cx=\"8\" cy=\"8\" r=\"6\" fill=\"none\" stroke=\"{}\" stroke-width=\"2\"/>",
            hex(arc)
        ));
    } else if elapsed > 0.0 {
        let angle = elapsed * std::f32::consts::TAU;
        let (x, y) = (8.0 + 6.0 * angle.sin(), 8.0 - 6.0 * angle.cos());
        svg.push_str(&format!(
            "<path d=\"M 8 2 A 6 6 0 {} 1 {x:.3} {y:.3}\" fill=\"none\" stroke=\"{}\" stroke-width=\"2\" stroke-linecap=\"round\"/>",
            u8::from(elapsed > 0.5),
            hex(arc)
        ));
    }
    svg.push_str("</svg>");
    svg
}

impl Component for NotificationCard {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let mut closing = use_state(|| false);
        let mut closing_down = use_state(|| false);
        let mut toggling = use_state(|| false);
        let mut toggling_down = use_state(|| false);
        let mut swiping = use_state(|| false);
        let mut origin = use_state(|| 0.0_f32);
        let press = use_press();
        let a11y_id = use_a11y();
        let data = &self.data;
        let hovered = hovering();
        let down = pressing();

        let text = DeskPaint::Text.color(&tokens);
        let muted = DeskPaint::Muted.color(&tokens);
        let column_width = self.width - PAD - (PAD + ICON + space::PAD.fixed_px());
        let small_image = data.image.is_some() && !data.large_image;
        let text_width = column_width - if small_image { SMALL_IMAGE + 8.0 } else { 0.0 };

        // The header: name, ring, and the time or the close button.
        let ring = self.expiry.filter(|_| !self.history).map(|elapsed| {
            let quantised = (elapsed * 100.0).round() / 100.0;
            let svg = ring_svg(
                quantised,
                DeskPaint::Outline.color(&tokens),
                tokens.accent,
            );
            rect()
                .width(Size::px(16.0))
                .height(Size::px(16.0))
                .a11y_role(AccessibilityRole::ProgressIndicator)
                .a11y_alt(crate::tr!(
                    "ui-notification-timeout",
                    percent = (quantised * 100.0).round() as i64
                ))
                .child(SvgViewer::new((svg.clone(), Bytes::from(svg))).width(Size::px(16.0)).height(Size::px(16.0)))
        });
        let on_dismiss = self.on_dismiss.clone();
        let close_button = rect()
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(crate::tr!("ui-notification-dismiss"))
            .a11y_id(a11y_id)
            .a11y_focusable(hovered)
            .tw(
                &tokens,
                &[
                    w(Dim::Control),
                    h(Dim::Control),
                    center(),
                    rounded(Radius::Control),
                    fill(if closing_down() {
                        DeskPaint::Pressed.color(&tokens)
                    } else if closing() {
                        DeskPaint::Hover.color(&tokens)
                    } else {
                        Color::TRANSPARENT
                    }),
                ],
            )
            .opacity(if hovered { 1.0 } else { 0.0 })
            .on_pointer_enter(move |_| closing.set(true))
            .on_pointer_leave(move |_| {
                closing.set(false);
                closing_down.set_if_modified(false);
            })
            .on_pointer_down(move |event: Event<PointerEventData>| {
                event.stop_propagation();
                closing_down.set(true);
            })
            .on_global_pointer_up(move |_| closing_down.set_if_modified(false))
            .on_press(move |event: Event<PressEventData>| {
                event.stop_propagation();
                if hovered && let Some(handler) = &on_dismiss {
                    handler.call(());
                }
            })
            .child(symbolic_icon("window-close-symbolic").size(IconSize::Control).colour(text));
        let header = rect()
            .tw(&tokens, &[w_full(), flex_row(), items(Align::Center), gap(S2)])
            .height(Size::px(HEADER))
            .child(
                rect().width(Size::flex(1.0)).child(
                    TextStyle {
                        weight: FontWeight::MEDIUM,
                        ..DESK_TEXT
                    }
                    .label_filled(
                        &tokens,
                        if data.app_name.is_empty() {
                            crate::tr!("ui-notification-default-title")
                        } else {
                            data.app_name.clone()
                        },
                        text,
                    )
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis),
                ),
            )
            .maybe_child(ring)
            .child(
                rect()
                    .width(Size::px(HEADER))
                    .height(Size::px(HEADER))
                    .child(
                        rect()
                            .width(Size::px(HEADER))
                            .height(Size::px(HEADER))
                            .center()
                            .opacity(if hovered { 0.0 } else { 1.0 })
                            .a11y_alt(crate::tr!("ui-notification-received", time = data.time_spoken.clone()))
                            .child(DESK_CAPTION.label_filled(&tokens, data.time.clone(), muted).max_lines(1)),
                    )
                    .child(
                        rect()
                            .position(Position::new_absolute().top(0.0).right(0.0))
                            .child(close_button),
                    ),
            );

        let summary = DESK_TEXT_STRONG
            .label_filled(
                &tokens,
                if data.summary.is_empty() {
                    crate::tr!("ui-notification-default-title")
                } else {
                    data.summary.clone()
                },
                text,
            )
            .width(Size::px(text_width))
            .max_lines(2)
            .text_overflow(TextOverflow::Ellipsis);
        let body = (!data.body.is_empty()).then(|| {
            TextStyle {
                leading: 1.2,
                ..DESK_TEXT
            }
            .label_filled(&tokens, data.body.clone(), muted)
            .width(Size::px(text_width))
            .max_lines(if self.expanded { 30 } else { 3 })
            .text_overflow(TextOverflow::Ellipsis)
        });
        let large = data.image.as_ref().filter(|_| data.large_image).map(|path| {
            ImageViewer::new(std::path::PathBuf::from(path))
                .width(Size::px(column_width))
                .height(Size::px(LARGE_IMAGE_MAX))
                .aspect_ratio(AspectRatio::Min)
                .image_cover(ImageCover::Center)
        });
        let buttons = (!data.actions.is_empty()).then(|| {
            let mut row = rect().tw(&tokens, &[flex_row(), gap(S2)]).width(Size::px(column_width));
            row = row.content(Content::wrap_spacing(8.0));
            for action in &data.actions {
                let key = action.key.clone();
                let handler = self.on_action.clone();
                let mut button = desk_button(action.label.clone(), move |()| {
                    if let Some(handler) = &handler {
                        handler.call(key.clone());
                    }
                });
                if let Some(icon) = action_icon(&action.key) {
                    button = button.icon(icon);
                }
                row = row.child(button);
            }
            row
        });
        let toggle = self.group.map(|group| {
            let on_toggle = self.on_toggle.clone();
            let ink = if toggling() || toggling_down() { text } else { muted };
            let label = if group.expanded {
                crate::tr!("ui-notification-group-less", count = group.count as i64)
            } else {
                crate::tr!("ui-notification-group-more", count = group.count as i64)
            };
            rect()
                .a11y_role(AccessibilityRole::Button)
                .a11y_alt(if group.expanded {
                    crate::tr!("ui-notification-group-collapse")
                } else {
                    crate::tr!("ui-notification-group-expand", count = group.count as i64)
                })
                .tw(
                    &tokens,
                    &[
                        h(Dim::Box7),
                        flex_row(),
                        items(Align::Center),
                        gap(S2),
                        px(Space::new(11.0, 10.0)),
                        fill(if toggling_down() {
                            DeskPaint::Pressed.color(&tokens)
                        } else if toggling() {
                            DeskPaint::Hover.color(&tokens)
                        } else {
                            DeskPaint::Elevated.color(&tokens)
                        }),
                    ],
                )
                .corner_radius(14.0)
                .on_pointer_enter(move |_| toggling.set(true))
                .on_pointer_leave(move |_| {
                    toggling.set(false);
                    toggling_down.set_if_modified(false);
                })
                .on_pointer_down(move |event: Event<PointerEventData>| {
                    event.stop_propagation();
                    toggling_down.set(true);
                })
                .on_global_pointer_up(move |_| toggling_down.set_if_modified(false))
                .on_press(move |event: Event<PressEventData>| {
                    event.stop_propagation();
                    if let Some(handler) = &on_toggle {
                        handler.call(());
                    }
                })
                .child(
                    TextStyle {
                        weight: FontWeight::MEDIUM,
                        ..DESK_CAPTION
                    }
                    .label_filled(&tokens, label, ink)
                    .max_lines(1),
                )
                .child(
                    rect()
                        .rotate(if group.expanded { 180.0 } else { 0.0 })
                        .child(symbolic_icon("pan-down-symbolic").size(IconSize::Mark).colour(ink)),
                )
        });
        let column = rect()
            .width(Size::px(column_width))
            .tw(&tokens, &[flex_col(), gap(Space::new(SPACING, SPACING))])
            .child(header)
            .child(summary)
            .maybe_child(body)
            .maybe_child(large)
            .maybe_child(buttons)
            .maybe_child(toggle);

        let natural = rect()
            .tw(&tokens, &[w_full(), flex_row(), gap(space::PAD)])
            .padding(Gaps::new(PAD, PAD, PAD, PAD))
            .child(rect().width(Size::px(ICON)).height(Size::px(ICON)).child(app_icon(data.icon.clone(), IconSize::App)))
            .child(column)
            .maybe_child(
                small_image
                    .then(|| data.image.clone())
                    .flatten()
                    .map(|path| {
                        rect()
                            .position(Position::new_absolute().top(HEADER + SPACING + PAD).right(PAD))
                            .child(
                                ImageViewer::new(std::path::PathBuf::from(path))
                                    .width(Size::px(SMALL_IMAGE))
                                    .height(Size::px(SMALL_IMAGE))
                                    .aspect_ratio(AspectRatio::Min),
                            )
                    }),
            );

        // `NotificationStack.qml`: the press layer over the fill, 0.4 while hovered and 1 while pressed, only on a card
        // a click does something to.
        let overlay_opacity = if !data.clickable {
            0.0
        } else if down {
            1.0
        } else if hovered {
            0.4
        } else {
            0.0
        };
        let surface = match self.fill {
            CardFill::Opaque => {
                let c = DeskPaint::Popup.color(&tokens);
                colour_from_argb(255, c.r(), c.g(), c.b())
            }
            CardFill::Translucent => DeskPaint::Popup.color(&tokens),
        };
        let layer = rect()
            .tw(&tokens, &[w_full(), h_full(), clip(), fill(surface)])
            .child(
                rect()
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .width(Size::fill())
                    .height(Size::fill())
                    .opacity(overlay_opacity)
                    .background(DeskPaint::Pressed.color(&tokens)),
            )
            .child(natural);

        let on_activate = self.on_activate.clone();
        let key_activate = self.on_activate.clone();
        let hover_in = self.on_hover.clone();
        let hover_out = self.on_hover.clone();
        let swipe_down = self.on_swipe.clone();
        let swipe_move = self.on_swipe.clone();
        let swipe_up = self.on_swipe.clone();
        let applied = self.offset;
        let frame = rect()
            .component("NotificationCard")
            .a11y_id(a11y_id)
            .a11y_role(AccessibilityRole::Group)
            .a11y_alt(format!("{}: {}", data.app_name, data.summary))
            .width(Size::px(self.width))
            .tw(&tokens, &[p(space::EDGE)])
            .on_pointer_enter(move |_| {
                hovering.set(true);
                if let Some(handler) = &hover_in {
                    handler.call(true);
                }
            })
            .on_pointer_leave(move |_| {
                hovering.set(false);
                if !swiping() {
                    pressing.set_if_modified(false);
                }
                if let Some(handler) = &hover_out {
                    handler.call(false);
                }
            })
            .on_pointer_down(move |event: Event<PointerEventData>| {
                pressing.set(true);
                swiping.set(false);
                origin.set(event.element_location().x as f32);
                press.begin(&event, None);
                let _ = &swipe_down;
            })
            .on_global_pointer_move(move |event: Event<PointerEventData>| {
                press.moved(&event);
                if !pressing() {
                    return;
                }
                let Some(handler) = &swipe_move else {
                    return;
                };
                // The pointer is measured in the card's own frame, which moves with the card: the offset
                // already applied is added back.
                let local = event.element_location().x as f32;
                let moved = local - origin() + applied;
                if swiping() || moved.abs() >= SWIPE_THRESHOLD && moved > 0.0 {
                    swiping.set(true);
                    handler.call(Swipe::Moved(moved.max(0.0)));
                }
            })
            .on_global_pointer_up(move |_| {
                press.release();
                if swiping() {
                    swiping.set(false);
                    if let Some(handler) = &swipe_up {
                        handler.call(Swipe::Released);
                    }
                }
                pressing.set_if_modified(false);
            })
            .on_press(move |event: Event<PressEventData>| {
                if press.tap(&event)
                    && !swiping()
                    && let Some(handler) = &on_activate
                {
                    handler.call(());
                }
            })
            .on_key_down(move |event: Event<KeyboardEventData>| {
                if is_activation_key(&event.key)
                    && let Some(handler) = &key_activate
                {
                    handler.call(());
                }
            });
        match self.draw {
            ChromeDraw::Tree => outlined_frame(
                frame,
                Desk::NOTIFICATION_RADIUS,
                DeskPaint::Outline.color(&tokens),
                Some(DeskPaint::OuterOutline.color(&tokens)),
            )
            .child(layer.tw(&tokens, &[rounded_by(Radius::Overlay, -space::EDGE.fixed_px())])),
            ChromeDraw::Host => frame.child(layer),
        }
    }
}

/// One group of the history: the cards of an application, newest first.
#[derive(Clone, Debug, PartialEq)]
pub struct HistoryGroup {
    /// The key that says which group a toggle belongs to.
    pub key: String,
    /// The cards, newest first, each with a key of its own.
    pub cards: Vec<(String, CardData)>,
    /// Whether all the cards are shown.
    pub expanded: bool,
}

/// How far down the `depth`th card of a collapsed stack sits, in steps of the stack's offset (`stackDepth`).
fn stack_depth(depth: usize) -> f32 {
    match depth {
        0 => 0.0,
        1 | 2 => depth as f32,
        _ => 2.0 + 2.0 * (1.0 - 0.65_f32.powi(depth as i32 - 2)),
    }
}

/// The history centre's list (`NotificationHistoryPopup.qml`): the groups, then "Clear all", or "No notifications".
pub fn notification_history(groups: Vec<HistoryGroup>) -> NotificationHistory {
    NotificationHistory {
        groups,
        on_activate: None,
        on_dismiss: None,
        on_action: None,
        on_toggle: None,
        on_clear: None,
    }
}

/// See [`notification_history`].
#[derive(PartialEq)]
pub struct NotificationHistory {
    groups: Vec<HistoryGroup>,
    on_activate: Option<EventHandler<String>>,
    on_dismiss: Option<EventHandler<String>>,
    on_action: Option<EventHandler<(String, String)>>,
    on_toggle: Option<EventHandler<String>>,
    on_clear: Option<EventHandler<()>>,
}

impl NotificationHistory {
    /// A card was clicked: its key.
    pub fn on_activate(mut self, handler: impl Into<EventHandler<String>>) -> Self {
        self.on_activate = Some(handler.into());
        self
    }

    /// A card's close button was pressed: its key.
    pub fn on_dismiss(mut self, handler: impl Into<EventHandler<String>>) -> Self {
        self.on_dismiss = Some(handler.into());
        self
    }

    /// An action button was pressed: the card's key and the action's.
    pub fn on_action(mut self, handler: impl Into<EventHandler<(String, String)>>) -> Self {
        self.on_action = Some(handler.into());
        self
    }

    /// A group's toggle was pressed: its key.
    pub fn on_toggle(mut self, handler: impl Into<EventHandler<String>>) -> Self {
        self.on_toggle = Some(handler.into());
        self
    }

    pub fn on_clear(mut self, handler: impl Into<EventHandler<()>>) -> Self {
        self.on_clear = Some(handler.into());
        self
    }
}

impl Component for NotificationHistory {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let make = |key: &str, data: &CardData| {
            let (activate, dismiss, action) = (self.on_activate.clone(), self.on_dismiss.clone(), self.on_action.clone());
            let (card_key, dismiss_key, action_key) = (key.to_owned(), key.to_owned(), key.to_owned());
            notification_card(data.clone())
                .history(true)
                .on_activate(move |()| {
                    if let Some(handler) = &activate {
                        handler.call(card_key.clone());
                    }
                })
                .on_dismiss(move |()| {
                    if let Some(handler) = &dismiss {
                        handler.call(dismiss_key.clone());
                    }
                })
                .on_action(move |action_id: String| {
                    if let Some(handler) = &action {
                        handler.call((action_key.clone(), action_id));
                    }
                })
        };
        let mut list = rect().width(Size::px(CARD_WIDTH)).tw(&tokens, &[flex_col(), gap(Space::new(GAP, GAP))]);
        for group in &self.groups {
            let Some((head_key, head)) = group.cards.first() else {
                continue;
            };
            let count = group.cards.len();
            let toggle_key = group.key.clone();
            let toggle = self.on_toggle.clone();
            let toggle_handler = move |()| {
                if let Some(handler) = &toggle {
                    handler.call(toggle_key.clone());
                }
            };
            if count == 1 {
                list = list.child(make(head_key, head));
            } else if group.expanded {
                let mut inner = rect()
                    .width(Size::px(CARD_WIDTH))
                    .tw(&tokens, &[flex_col(), gap(Space::new(GAP, GAP)), p(Space::new(GROUP_PAD, GROUP_PAD))])
                    .corner_radius(Desk::NOTIFICATION_RADIUS + 4.0)
                    .background(DeskPaint::Elevated.color(&tokens).with_af32(0.55));
                for (index, (key, data)) in group.cards.iter().enumerate() {
                    let card = make(key, data).width(CARD_WIDTH - 2.0 * GROUP_PAD).expanded(true);
                    inner = inner.child(if index == 0 {
                        card.group(Some(GroupToggle { count, expanded: true }))
                            .on_toggle(toggle_handler.clone())
                    } else {
                        card
                    });
                }
                list = list.child(inner);
            } else {
                // The head card with the ones behind it peeking out below.
                let behind = (count - 1).min(STACK_CARDS - 1);
                let head_card = make(head_key, head)
                    .group(Some(GroupToggle { count, expanded: false }))
                    .on_toggle(toggle_handler.clone());
                let stack = rect().child(CardStack {
                    head: head_card.into_element(),
                    behind,
                });
                list = list.child(stack);
            }
        }
        let empty = self.groups.iter().all(|group| group.cards.is_empty());
        let body = if empty {
            rect()
                .width(Size::px(CARD_WIDTH))
                .height(Size::px(56.0))
                .center()
                .child(DESK_TEXT.label_filled(&tokens, crate::tr!("ui-notification-empty"), DeskPaint::Muted.color(&tokens)))
        } else {
            list
        };
        let on_clear = self.on_clear.clone();
        let clear = rect().width(Size::px(CARD_WIDTH)).content(Content::Flex).child(
            rect().width(Size::flex(1.0)),
        );
        let _ = clear;
        rect()
            .component("NotificationHistory")
            .width(Size::px(CARD_WIDTH))
            .tw(&tokens, &[flex_col(), gap(Space::new(4.0, 4.0))])
            .child(body)
            .child(
                rect()
                    .width(Size::px(CARD_WIDTH))
                    .main_align(Alignment::End)
                    .child(
                        desk_button(crate::tr!("ui-notification-clear-all"), move |()| {
                            if let Some(handler) = &on_clear {
                                handler.call(());
                            }
                        })
                        .compact(),
                    ),
            )
    }
}

/// A collapsed stack: the head card, with `behind` card backs peeking out below it.
#[derive(PartialEq)]
struct CardStack {
    head: Element,
    behind: usize,
}

impl Component for CardStack {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut height = use_state(|| 0.0_f32);
        let reach = stack_depth(self.behind) * STACK_DOWN;
        let mut stack = rect().width(Size::px(CARD_WIDTH)).padding(Gaps::new(0.0, 0.0, reach, 0.0));
        for depth in (1..=self.behind).rev() {
            let step = stack_depth(depth);
            let frame = outlined_frame(
                rect()
                    .width(Size::px(CARD_WIDTH - 2.0 * step * STACK_IN))
                    .height(Size::px(height()))
                    .background(DeskPaint::Popup.color(&tokens)),
                Desk::NOTIFICATION_RADIUS,
                DeskPaint::Outline.color(&tokens),
                Some(DeskPaint::OuterOutline.color(&tokens)),
            );
            stack = stack.child(
                rect()
                    .position(Position::new_absolute().top(step * STACK_DOWN).left(step * STACK_IN))
                    .opacity((1.0 - step.floor() * 0.12).max(0.45))
                    .child(frame),
            );
        }
        stack.child(
            rect()
                .on_sized(move |event: Event<SizedEventData>| height.set_if_modified(event.area.height()))
                .child(self.head.clone()),
        )
    }
}
