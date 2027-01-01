//! The notification card: `NotificationStack.qml`'s delegate and its group toggle. The history centre's list of cards
//! is in [`super::notification_history`].
//!
//! A card is 384 px wide: a 32 px application icon at the top left, and to its right a column of the header (the
//! application name, the expiry ring, the time, and a close button that replaces the time while the pointer is over the
//! card), the summary (two lines), the body (three lines, thirty when its group is expanded), a picture and the action
//! buttons. A small picture sits at the right edge under the header. The card is filled with the popup surface and has a
//! 16 px corner.
//!
//! [`notification_card`] draws one card and holds only the pointer state: what it shows, and what a click, a swipe or a
//! button does, come from the caller.

use bytes::Bytes;
use freya::prelude::*;

use super::control::desk_button;
use super::popup::ChromeDraw;
use super::symbolic::symbolic_icon;
use crate::app_icon::app_icon;
use crate::component::ComponentName;
use crate::controls::path_label::{text_height, text_width};
use crate::controls::press::use_press;
use crate::style::desktop::{notification_frame, space};
use crate::style::*;
use crate::surface::{is_activation_key, use_tokens};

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
/// The corner of a card in a menu (`Theme.menuWidgetRadius`: the menu's 20 less its 8 px inset).
const MENU_RADIUS: f32 = 12.0;
/// How far the next card of a collapsed stack peeks out, and how far in it is drawn, per step.
pub(super) const STACK_DOWN: f32 = 8.0;
pub(super) const STACK_IN: f32 = 6.0;
/// How many cards of a collapsed stack are drawn.
pub(super) const STACK_CARDS: usize = 4;
/// The gap between cards and between groups.
pub(super) const GAP: f32 = 8.0;
/// The room round the cards of an expanded group, in its backdrop.
pub(super) const GROUP_PAD: f32 = 6.0;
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
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroupToggle {
    /// How many cards the group has.
    pub count: usize,
    /// Whether it shows all of them.
    pub expanded: bool,
    /// How far the count has rolled down by one, 0 to 1: the card under a stack's head shows it while the head is dragged
    /// away (`countProgress`).
    pub roll: f32,
}

/// What the pointer does to a card.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Swipe {
    /// The pointer went down on the card: whatever motion plays on it stops where the card is.
    Pressed,
    /// The card should be `offset` px to the right of its place, following the pointer.
    Moved(f32),
    /// The pointer was released after a press: whether it was a swipe is for whoever heard `Moved`.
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

/// A card for `data`.
pub fn notification_card(data: CardData) -> NotificationCard {
    NotificationCard {
        data,
        width: CARD_WIDTH,
        draw: ChromeDraw::Tree,
        fill: CardFill::Opaque,
        history: false,
        menu: false,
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

/// How tall the card of `data` is in a menu `width` wide (see [`NotificationCard::in_menu`]): the room the card's content takes
/// laid out as it is drawn, which a menu has to know before the card exists. The summary takes up to two lines, the body up to
/// three, a large picture is as tall as it gets, and the buttons wrap onto as many rows as `width` makes.
pub fn menu_card_height(data: &CardData, width: f32) -> f32 {
    let column_width = width - PAD - (PAD + ICON + space::PAD.fixed_px());
    let small_image = data.image.is_some() && !data.large_image;
    let text_width_px = column_width - if small_image { SMALL_IMAGE + 8.0 } else { 0.0 };
    let summary = if data.summary.is_empty() {
        crate::tr!("ui-notification-default-title")
    } else {
        data.summary.clone()
    };
    let mut column = HEADER + SPACING + text_height(&summary, DESK_TEXT_STRONG, text_width_px, 2);
    let body = text_height(&data.body, DESK_TEXT.line_spacing(1.2), text_width_px, 3);
    if body > 0.0 {
        column += SPACING + body;
    }
    if data.image.is_some() && data.large_image {
        column += SPACING + LARGE_IMAGE_MAX;
    }
    if !data.actions.is_empty() {
        column += SPACING + buttons_height(&data.actions, column_width);
    }
    PAD + column.max(content_floor(small_image)) + PAD
}

/// The least a card's content is tall: the icon, or with a small picture the header, the gap and the picture
/// (`NotificationStack.qml:539`: `naturalHeight` is the larger of the column and `notificationHeaderHeight + notificationSpacing
/// + 40`), so a card of one line is as tall as its picture.
fn content_floor(small_image: bool) -> f32 {
    if small_image {
        HEADER + SPACING + SMALL_IMAGE
    } else {
        ICON
    }
}

/// The rows of a card's buttons, 8 px apart, `width` wide: each button is as wide as its label, its glyph and 8 px either side
/// (at least 36), and a label wider than the room wraps inside a button of the room's width.
fn buttons_height(actions: &[CardAction], width: f32) -> f32 {
    let (control, gap) = (36.0, S2.fixed_px());
    let mut used = 0.0;
    let mut tallest = 0.0_f32;
    let mut height = 0.0;
    for action in actions {
        let glyph = if action_icon(&action.key).is_some() {
            16.0 + gap
        } else {
            0.0
        };
        let natural = (text_width(&action.label, DESK_TEXT) + glyph + 2.0 * gap).max(control);
        let (wide, tall) = if natural > width {
            let room = (width - 2.0 * gap - glyph).max(0.0);
            let lines = text_height(&action.label, DESK_TEXT, room, usize::MAX);
            (width, (lines + 2.0 * gap).max(control))
        } else {
            (natural, control)
        };
        if used > 0.0 && used + gap + wide > width {
            height += tallest + gap;
            used = 0.0;
            tallest = 0.0;
        }
        used += if used > 0.0 { gap + wide } else { wide };
        tallest = tallest.max(tall);
    }
    height + tallest
}

/// See [`notification_card`].
#[derive(Clone, PartialEq)]
pub struct NotificationCard {
    data: CardData,
    width: f32,
    draw: ChromeDraw,
    fill: CardFill,
    history: bool,
    menu: bool,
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

    /// The card as a menu holds it (`DockNotifications.qml`: `cardBackground: Theme.menuWidgetBackground`, `cardRadius:
    /// Theme.menuWidgetRadius`, no border and no shadow, `historyMode`): `width` wide, in the menu's raised colour with a 12 px
    /// corner and no outline. Heights are [`menu_card_height`].
    pub fn in_menu(mut self, width: f32) -> Self {
        self.width = width;
        self.menu = true;
        self.history = true;
        self
    }

    /// How tall the card is as a menu holds it: [`menu_card_height`] at the card's width.
    pub(super) fn menu_height(&self) -> f32 {
        menu_card_height(&self.data, self.width)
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

    /// How far a swipe has moved the card's own window, for a card alone in a popup that the host moves (a toast). The pointer's
    /// coordinates in that window shift by it, so the drag adds it back. A card the tree moves (`offset_x`) sits in a window that
    /// stays where it is and takes no offset.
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
        let mut origin_applied = use_state(|| 0.0_f32);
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
            let ring_edge = Dim::Box4.px();
            let svg = ring_svg(
                quantised,
                DeskPaint::Outline.color(&tokens),
                Paint::Accent.color(&tokens),
            );
            rect()
                .tw(&tokens, &[w(Dim::Box4), h(Dim::Box4)])
                .a11y_role(AccessibilityRole::ProgressIndicator)
                .a11y_alt(crate::tr!(
                    "ui-notification-timeout",
                    percent = (quantised * 100.0).round() as i64
                ))
                .child(
                    SvgViewer::new((svg.clone(), Bytes::from(svg)))
                        .width(Size::px(ring_edge))
                        .height(Size::px(ring_edge)),
                )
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
                    if closing_down() {
                        fill(DeskPaint::Pressed.color(&tokens))
                    } else if closing() {
                        fill(DeskPaint::Hover.color(&tokens))
                    } else {
                        bg(Paint::Transparent)
                    },
                ],
            )
            .opacity(if hovered { 1.0 } else { 0.0 })
            .on_pointer_over(move |_| closing.set(true))
            .on_pointer_out(move |_| {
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
            .child(
                symbolic_icon("window-close-symbolic")
                    .size(IconSize::Control)
                    .colour(text),
            );
        let header = rect()
            .tw(
                &tokens,
                &[
                    w_full(),
                    flex_row(),
                    grow_children(),
                    items(Align::Center),
                    gap(S2),
                ],
            )
            .height(Size::px(HEADER))
            .child(
                rect().width(Size::flex(1.0)).child(
                    DESK_TEXT_MEDIUM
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
                            .tw(&tokens, &[center()])
                            .opacity(if hovered { 0.0 } else { 1.0 })
                            .a11y_alt(crate::tr!(
                                "ui-notification-received",
                                time = data.time_spoken.clone()
                            ))
                            .child(
                                DESK_CAPTION
                                    .label_filled(&tokens, data.time.clone(), muted)
                                    .max_lines(1),
                            ),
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
            DESK_TEXT
                .line_spacing(1.2)
                .label_filled(&tokens, data.body.clone(), muted)
                .width(Size::px(text_width))
                .max_lines(if self.expanded { 30 } else { 3 })
                .text_overflow(TextOverflow::Ellipsis)
        });
        let large = data
            .image
            .as_ref()
            .filter(|_| data.large_image)
            .map(|path| {
                ImageViewer::new(std::path::PathBuf::from(path))
                    .width(Size::px(column_width))
                    .height(Size::px(LARGE_IMAGE_MAX))
                    .aspect_ratio(AspectRatio::Min)
                    .image_cover(ImageCover::Center)
            });
        let buttons = (!data.actions.is_empty()).then(|| {
            let mut row = rect()
                .tw(&tokens, &[flex_row(), gap(S2)])
                .width(Size::px(column_width));
            row = row.tw(&tokens, &[wrap(S2)]);
            for action in &data.actions {
                let key = action.key.clone();
                let handler = self.on_action.clone();
                // `NotificationStack.qml:1199`: `horizontalPadding: Theme.gap`, 8 px where the default is 12.
                let mut button = desk_button(action.label.clone(), move |()| {
                    if let Some(handler) = &handler {
                        handler.call(key.clone());
                    }
                })
                .horizontal_padding(S2)
                .wrap_label(column_width);
                if let Some(icon) = action_icon(&action.key) {
                    button = button.icon(icon);
                }
                row = row.child(button);
            }
            row
        });
        let toggle = self.group.map(|group| {
            let on_toggle = self.on_toggle.clone();
            let ink = if toggling() || toggling_down() {
                text
            } else {
                muted
            };
            let label = if group.expanded {
                crate::tr!("ui-notification-group-less")
            } else {
                crate::tr!("ui-notification-group-more")
            };
            let roll = group.roll.clamp(0.0, 1.0);
            let counter_style = DESK_CAPTION_MEDIUM;
            let counter = rect()
                .tw(&tokens, &[clip(), pb(Space::new(2.0, 2.0))])
                .child(
                    rect().offset_y(1.0 - roll * 8.0).opacity(1.0 - roll).child(
                        counter_style
                            .label_filled(&tokens, group.count.to_string(), ink)
                            .max_lines(1),
                    ),
                )
                .child(
                    rect()
                        .position(
                            Position::new_absolute()
                                .top(1.0 + (1.0 - roll) * 8.0)
                                .left(0.0),
                        )
                        .opacity(roll)
                        .child(
                            counter_style
                                .label_filled(
                                    &tokens,
                                    group.count.saturating_sub(1).max(1).to_string(),
                                    ink,
                                )
                                .max_lines(1),
                        ),
                );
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
                        rounded(Radius::Chip),
                        fill(if toggling_down() {
                            DeskPaint::Pressed.color(&tokens)
                        } else if toggling() {
                            DeskPaint::Hover.color(&tokens)
                        } else {
                            DeskPaint::Elevated.color(&tokens)
                        }),
                    ],
                )
                .on_pointer_over(move |_| toggling.set(true))
                .on_pointer_out(move |_| {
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
                    rect()
                        .tw(&tokens, &[flex_row(), items(Align::Center), gap(S1)])
                        .child(counter)
                        .child(
                            DESK_CAPTION_MEDIUM
                                .label_filled(&tokens, label, ink)
                                .max_lines(1),
                        ),
                )
                .child(
                    rect()
                        .rotate(if group.expanded { 180.0 } else { 0.0 })
                        .child(
                            symbolic_icon("pan-down-symbolic")
                                .size(IconSize::Mark)
                                .colour(ink),
                        ),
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
            .tw(
                &tokens,
                &[
                    w_full(),
                    flex_row(),
                    gap(space::PAD),
                    p(Space::new(PAD, PAD)),
                ],
            )
            // ui-lint: allow(a floor under the card's content, the header, gap and picture of a card with a small picture)
            .min_height(Size::px(2.0 * PAD + content_floor(small_image)))
            .child(
                rect()
                    .width(Size::px(ICON))
                    .height(Size::px(ICON))
                    .child(app_icon(data.icon.clone(), IconSize::App)),
            )
            .child(column)
            .maybe_child(
                small_image
                    .then(|| data.image.clone())
                    .flatten()
                    .map(|path| {
                        rect()
                            .position(
                                Position::new_absolute()
                                    .top(HEADER + SPACING + PAD)
                                    .right(PAD),
                            )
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
        let surface = if self.menu {
            DeskPaint::Elevated.color(&tokens)
        } else {
            match self.fill {
                CardFill::Opaque => {
                    let c = DeskPaint::Popup.color(&tokens);
                    colour_from_argb(255, c.r(), c.g(), c.b())
                }
                CardFill::Translucent => DeskPaint::Popup.color(&tokens),
            }
        };
        let layer = rect()
            .tw(&tokens, &[w_full(), clip(), fill(surface)])
            .child(
                rect()
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .width(Size::fill())
                    .height(Size::fill())
                    .opacity(overlay_opacity)
                    .tw(&tokens, &[fill(DeskPaint::Pressed.color(&tokens))]),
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
            .maybe(!self.menu, |frame| frame.tw(&tokens, &[p(space::EDGE)]))
            // `over` and `out`, not `enter` and `leave`: those fire for the card's own area only, so the pointer going onto the
            // close button or an action would count as leaving the card, hide the close button and drop the click.
            .on_pointer_over(move |_| {
                hovering.set(true);
                if let Some(handler) = &hover_in {
                    handler.call(true);
                }
            })
            .on_pointer_out(move |_| {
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
                origin.set(event.global_location().x as f32);
                origin_applied.set(applied);
                press.begin(&event, None);
                if let Some(handler) = &swipe_down {
                    handler.call(Swipe::Pressed);
                }
            })
            .on_global_pointer_move(move |event: Event<PointerEventData>| {
                press.moved(&event);
                if !pressing() {
                    return;
                }
                let Some(handler) = &swipe_move else {
                    return;
                };
                // The pointer is read in the window's own coordinates, which no layout of the card shifts. `element_location` is
                // relative to the card's frame, and in a session the head of a history stack read 12 px further along than the
                // pointer had moved (a 40 px drag travelled 52 px and dismissed it). A host that moves the card's window moves
                // those coordinates under the pointer, so the offset applied since the origin is added back. Pressing a card that
                // is sliding makes the host stop it where the host thinks it is drawn, which moves the window under the pointer,
                // so until the swipe starts a changed offset takes the origin over: the swipe goes on from where the card is
                // held, as the QML's does from its activation point.
                let at = event.global_location().x as f32;
                if !swiping() && (applied - origin_applied()).abs() >= 0.5 {
                    origin.set(at);
                    origin_applied.set(applied);
                    return;
                }
                let travel = at - origin() + applied - origin_applied();
                if swiping() || travel.abs() >= SWIPE_THRESHOLD {
                    swiping.set(true);
                    handler.call(Swipe::Moved((origin_applied() + travel).max(0.0)));
                }
            })
            .on_global_pointer_up(move |_| {
                press.release();
                let pressed = pressing();
                swiping.set_if_modified(false);
                pressing.set_if_modified(false);
                if pressed && let Some(handler) = &swipe_up {
                    handler.call(Swipe::Released);
                }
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
        if self.menu {
            return frame
                .child(layer.tw(&tokens, &[rounded_px(MENU_RADIUS)]))
                .into_element();
        }
        match self.draw {
            ChromeDraw::Tree => notification_frame(frame, &tokens)
                .child(layer.tw(
                    &tokens,
                    &[rounded_by(Radius::Overlay, -space::EDGE.fixed_px())],
                ))
                .into_element(),
            ChromeDraw::Host => frame.child(layer).into_element(),
        }
    }
}
