//! The history centre's list (`NotificationHistoryPopup.qml`) and the swipe of its cards (`NotificationStack.qml`).
//!
//! [`notification_history`] lays groups of cards out as the history centre does: a single card, a collapsed stack (the
//! head card with up to three cards peeking out under it) or an expanded group on a backdrop, and under them the
//! "Clear all" button, or "No notifications" when there are none. A list taller than [`NotificationHistory::max_height`]
//! scrolls. A card follows a swipe to the right; dragging the head of a collapsed stack reveals the card under it.

use freya::prelude::*;

use super::control::desk_button;
use super::notification::{
    CARD_WIDTH, CardData, CardFill, DISMISS_DISTANCE, GAP, GROUP_PAD, GroupToggle,
    NotificationCard, STACK_CARDS, STACK_DOWN, STACK_IN, Swipe, notification_card,
};
use crate::component::ComponentName;
use crate::motion::use_tween_curve;
use crate::style::desktop::notification_frame;
use crate::style::*;
use crate::surface::use_tokens;
use crate::theme::Tokens;

/// The room under the last card of the list (`NotificationStack.bottomInset`).
const LIST_INSET: f32 = 16.0;
/// The width of the list's viewport: the column and the room right of it (`NotificationStack.trailingInset`, `Theme.padding`),
/// where a dragged card keeps going and the cards' shadows reach before the viewport cuts them.
const VIEWPORT_WIDTH: f32 = CARD_WIDTH + 12.0;
/// How far the list's bottom edge fades while more of it is below (`NotificationStack.qml:357`: 64 px).
const BOTTOM_FADE: f32 = 64.0;
/// How long a wheel notch takes to move the list, out cubic (`NotificationStack.qml:400-401`); none under reduced motion.
const WHEEL_MS: u64 = 110;

/// The curve of the list's wheel glide, as the plain function the scroll view takes.
fn wheel_ease(t: f32) -> f32 {
    Curve::OutCubic.at(t)
}

/// The width of a card in an expanded group: the card's width less the group backdrop's padding on both sides.
const GROUP_CARD_WIDTH: f32 = CARD_WIDTH - 2.0 * GROUP_PAD;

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

/// How much of a card behind the head shows through, by its depth (`depthOpacity`).
fn depth_opacity(depth: usize) -> f32 {
    (1.0 - depth as f32 * 0.12).max(0.45)
}

/// How far the card under the head is revealed when the head is `travel` px to the right: an out cubic over the first
/// 35 % of the card's width (`NotificationStack.dragProgress`).
fn reveal_of(travel: f32) -> f32 {
    let fraction = (travel / (CARD_WIDTH * 0.35)).clamp(0.0, 1.0);
    1.0 - (1.0 - fraction).powi(3)
}

/// How tall the card at `depth` of a collapsed stack is drawn while the head is dragged `advance` (0 to 1) of the way: the card under
/// a group of two grows (or shrinks) from the head's height `head` to its own `natural` one as it is uncovered, and every other card
/// is the head's height (`NotificationStack.qml:553`: `layoutHeight + (naturalHeight - layoutHeight) * (groupCount === 2 ? revealProgress : 0)`).
/// The list's layout keeps the head's height: only the drawing changes. `natural` is `0` until the card has been drawn once.
pub(crate) fn back_height(
    depth: usize,
    count: usize,
    head: f32,
    natural: f32,
    advance: f32,
) -> f32 {
    if depth == 1 && count == 2 && natural > 0.0 {
        head + (natural - head) * advance
    } else {
        head
    }
}

/// The history centre's list (`NotificationHistoryPopup.qml`): the groups, then "Clear all", or "No notifications".
pub fn notification_history(groups: Vec<HistoryGroup>) -> NotificationHistory {
    NotificationHistory {
        groups,
        max_height: None,
        clearing: false,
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
    max_height: Option<f32>,
    clearing: bool,
    on_activate: Option<EventHandler<String>>,
    on_dismiss: Option<EventHandler<String>>,
    on_action: Option<EventHandler<(String, String)>>,
    on_toggle: Option<EventHandler<String>>,
    on_clear: Option<EventHandler<()>>,
}

impl NotificationHistory {
    /// The tallest the list grows, with the room under its last card, before it scrolls
    /// (`NotificationHistoryPopup.listHeight`).
    pub fn max_height(mut self, max_height: Option<f32>) -> Self {
        self.max_height = max_height;
        self
    }

    /// Every card slides out to the right (what "Clear all" does before the cards are removed).
    pub fn clearing(mut self, clearing: bool) -> Self {
        self.clearing = clearing;
        self
    }

    /// A card was clicked: its key.
    pub fn on_activate(mut self, handler: impl Into<EventHandler<String>>) -> Self {
        self.on_activate = Some(handler.into());
        self
    }

    /// A card was dismissed, by its close button or by a swipe, and has slid out: its key.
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

/// How long a card takes to slide out or back (`Theme.notificationMotion`).
fn slide_ms(tokens: &Tokens) -> u64 {
    DeskMotion::NotificationEnter.duration(tokens)
}

/// Where a card of the history is in its swipe (`NotificationStack.qml`'s `dragOffset`, `snapBack` and `dismissAnimated`).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Slide {
    /// In its place.
    Resting,
    /// Following the pointer, this far to the right.
    Dragging(f32),
    /// The pointer went down on it while it slid, or at rest: it stays where it was drawn, until the pointer moves or lets go.
    Held(f32),
    /// Let go short of [`DISMISS_DISTANCE`]: sliding back from this far.
    Returning(f32),
    /// Let go past it, or dismissed with the close button: sliding out from this far.
    Leaving(f32),
    /// Slid out and dismissed; the list removes it.
    Gone,
}

impl Slide {
    /// Whether a motion is playing, which the tween's progress drives.
    fn plays(self) -> bool {
        matches!(self, Slide::Returning(_) | Slide::Leaving(_))
    }

    /// How far to the right the card is, `progress` (0 to 1) of the way through the motion that is playing.
    fn offset(self, progress: f32) -> f32 {
        let out = CARD_WIDTH + 12.0;
        match self {
            Slide::Resting => 0.0,
            Slide::Held(offset) | Slide::Dragging(offset) => offset,
            Slide::Returning(from) => from * (1.0 - progress),
            Slide::Leaving(from) => from + (out - from) * progress,
            Slide::Gone => out,
        }
    }

    /// The pointer went down on a card drawn `shown` px to the right: a motion that plays on it stops there
    /// (`NotificationStack.qml`'s `interruptMotion`).
    fn pressed(self, shown: f32) -> Self {
        match self {
            Slide::Returning(_) | Slide::Leaving(_) => Slide::Held(shown),
            other => other,
        }
    }

    /// The pointer moved a swipe to `offset`.
    fn moved(self, offset: f32) -> Self {
        match self {
            Slide::Gone => self,
            _ => Slide::Dragging(offset),
        }
    }

    /// The pointer was let go: a swipe past [`DISMISS_DISTANCE`] dismisses the card, and a card let go anywhere else slides back.
    fn released(self) -> Self {
        match self {
            Slide::Dragging(offset) if offset >= DISMISS_DISTANCE => Slide::Leaving(offset),
            Slide::Dragging(offset) | Slide::Held(offset) => Slide::Returning(offset),
            other => other,
        }
    }
}

/// A card of the history with the swipe of `NotificationStack.qml`: it follows the pointer to the right; let go past
/// [`DISMISS_DISTANCE`] it slides out and is dismissed, short of it it slides back. The close button slides it out too.
#[derive(Clone, PartialEq)]
struct HistoryCard {
    card: NotificationCard,
    on_dismiss: Option<EventHandler<()>>,
    /// Told how far the card is to the right, each time that changes.
    on_travel: Option<EventHandler<f32>>,
}

impl Component for HistoryCard {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut slide = use_state(|| Slide::Resting);
        let playing = slide().plays();
        let progress = use_tween_curve(
            if playing { 1.0 } else { 0.0 },
            if playing { slide_ms(&tokens) } else { 0 },
            DeskMotion::NotificationEnter.curve(),
        );
        let shown = slide().offset(progress);

        let dismiss = self.on_dismiss.clone();
        use_side_effect_with_deps(
            &(progress.to_bits(), playing),
            move |&(bits, playing): &(u32, bool)| {
                if !playing || f32::from_bits(bits) < 0.999 {
                    return;
                }
                let current = *slide.peek();
                match current {
                    Slide::Returning(_) => slide.set(Slide::Resting),
                    Slide::Leaving(_) => {
                        slide.set(Slide::Gone);
                        if let Some(handler) = &dismiss {
                            handler.call(());
                        }
                    }
                    _ => {}
                }
            },
        );
        let travel = self.on_travel.clone();
        use_side_effect_with_deps(&shown.to_bits(), move |&bits: &u32| {
            if let Some(handler) = &travel {
                handler.call(f32::from_bits(bits));
            }
        });

        // No `.offset(shown)` here: the card moves inside the tree (`offset_x` below), its window and the pointer's coordinates in
        // it stay put, so the drag is already measured from where it began. `offset` is for a card whose window moves.
        let card = self
            .card
            .clone()
            .on_dismiss(move |()| {
                let current = *slide.peek();
                if !matches!(current, Slide::Leaving(_) | Slide::Gone) {
                    slide.set(Slide::Leaving(shown));
                }
            })
            .on_swipe(move |swipe: Swipe| {
                let current = *slide.peek();
                slide.set(match swipe {
                    Swipe::Pressed => current.pressed(shown),
                    Swipe::Moved(offset) => current.moved(offset),
                    Swipe::Released => current.released(),
                });
            });
        rect().offset_x(shown).child(card)
    }
}

/// A collapsed stack: the head card, and the cards behind it peeking out below. Dragging the head to the right reveals the
/// card under it and moves the ones behind it up a step (`NotificationStack.qml`'s `stackAdvance`).
#[derive(PartialEq)]
struct CardStack {
    head: NotificationCard,
    on_dismiss: Option<EventHandler<()>>,
    /// The card under the head, which is revealed by a drag.
    next: Option<NotificationCard>,
    /// How many cards the group has.
    count: usize,
    /// How many card backs are drawn.
    behind: usize,
}

impl Component for CardStack {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut height = use_state(|| 0.0_f32);
        let mut travel = use_state(|| 0.0_f32);
        // How tall the card under the head is by itself, once it has been drawn (`naturalHeight`).
        let mut natural = use_state(|| 0.0_f32);
        let advance = reveal_of(travel());
        let reach = stack_depth(self.behind) * STACK_DOWN;
        let mut stack = rect()
            .width(Size::px(CARD_WIDTH))
            .tw(&tokens, &[pb(Space::new(reach, reach))]);
        for depth in (1..=self.behind).rev() {
            let step = stack_depth(depth);
            let ahead = step - stack_depth(depth - 1);
            let inset = (step - ahead * advance).max(0.0) * STACK_IN;
            let top = (step - ahead * advance) * STACK_DOWN;
            let opacity =
                depth_opacity(depth) + (depth_opacity(depth - 1) - depth_opacity(depth)) * advance;
            let width = CARD_WIDTH - 2.0 * inset;
            let revealed = (depth == 1).then(|| self.next.clone()).flatten();
            // The card under a group of two grows (or shrinks) from the head's height to its own as it is uncovered
            // (`NotificationStack.qml:553`: `layoutHeight + (naturalHeight - layoutHeight) * (groupCount === 2 ? revealProgress : 0)`).
            // The list's layout keeps the head's height: only the drawing changes.
            let tall = back_height(depth, self.count, height(), natural(), advance);
            let back = notification_frame(
                rect()
                    .width(Size::px(width))
                    .height(Size::px(tall))
                    .tw(&tokens, &[fill(DeskPaint::Popup.color(&tokens))]),
                &tokens,
            );
            let mut card = rect()
                .position(Position::new_absolute().top(top).left(inset))
                .opacity(opacity)
                .width(Size::px(width))
                .height(Size::px(tall))
                .tw(&tokens, &[clip()])
                .child(back);
            if let Some(next) = revealed
                && advance > 0.0
            {
                // The card under the head fades its contents in as it is uncovered, and shows the group's toggle
                // with the count rolling down by one when the group has more than two. Only it is cut to the back's size:
                // the back keeps its shadow and its outer outline outside it.
                let toggle = (self.count > 2).then_some(GroupToggle {
                    count: self.count,
                    expanded: false,
                    roll: advance,
                });
                card = card.child(
                    rect()
                        .position(Position::new_absolute().top(0.0).left(0.0))
                        .width(Size::px(width))
                        .height(Size::px(height()))
                        .tw(&tokens, &[clip()])
                        .opacity(advance)
                        .on_sized(move |event: Event<SizedEventData>| {
                            natural.set_if_modified(event.area.height())
                        })
                        .child(next.width(width).group(toggle)),
                );
            }
            stack = stack.child(card);
        }
        let on_travel = EventHandler::new(move |offset: f32| {
            travel.set_if_modified(offset);
        });
        stack.child(
            rect()
                .on_sized(move |event: Event<SizedEventData>| {
                    height.set_if_modified(event.area.height())
                })
                .child(HistoryCard {
                    card: self.head.clone(),
                    on_dismiss: self.on_dismiss.clone(),
                    on_travel: Some(on_travel),
                }),
        )
    }
}

impl Component for NotificationHistory {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut content_height = use_state(|| 0.0_f32);
        let controller = use_hook(|| ScrollController::new(0, 0));
        let make = |key: &str, data: &CardData| {
            let (activate, action) = (self.on_activate.clone(), self.on_action.clone());
            let (card_key, action_key) = (key.to_owned(), key.to_owned());
            notification_card(data.clone())
                .history(true)
                .on_activate(move |()| {
                    if let Some(handler) = &activate {
                        handler.call(card_key.clone());
                    }
                })
                .on_action(move |action_id: String| {
                    if let Some(handler) = &action {
                        handler.call((action_key.clone(), action_id));
                    }
                })
        };
        let dismiss_of = |key: &str| {
            let (dismiss, key) = (self.on_dismiss.clone(), key.to_owned());
            EventHandler::new(move |()| {
                if let Some(handler) = &dismiss {
                    handler.call(key.clone());
                }
            })
        };
        let mut list = rect().width(Size::px(CARD_WIDTH)).tw(
            &tokens,
            &[
                pb(Space::new(LIST_INSET, LIST_INSET)),
                flex_col(),
                gap(Space::new(GAP, GAP)),
            ],
        );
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
                list = list.child(rect().key(head_key).child(HistoryCard {
                    card: make(head_key, head),
                    on_dismiss: Some(dismiss_of(head_key)),
                    on_travel: None,
                }));
            } else if group.expanded {
                let mut inner = rect()
                    .width(Size::px(CARD_WIDTH))
                    .tw(
                        &tokens,
                        &[
                            flex_col(),
                            gap(Space::new(GAP, GAP)),
                            p(Space::new(GROUP_PAD, GROUP_PAD)),
                        ],
                    )
                    .tw(
                        &tokens,
                        &[
                            rounded(Radius::Overlay),
                            fill(DeskPaint::Elevated.color(&tokens).with_af32(0.55)),
                        ],
                    );
                for (index, (key, data)) in group.cards.iter().enumerate() {
                    let card = make(key, data).width(GROUP_CARD_WIDTH).expanded(true);
                    let card = if index == 0 {
                        card.group(Some(GroupToggle {
                            count,
                            expanded: true,
                            roll: 0.0,
                        }))
                        .on_toggle(toggle_handler.clone())
                    } else {
                        card
                    };
                    inner = inner.child(rect().key(key).child(HistoryCard {
                        card,
                        on_dismiss: Some(dismiss_of(key)),
                        on_travel: None,
                    }));
                }
                list = list.child(rect().key(&group.key).child(inner));
            } else {
                // The head card with the ones behind it peeking out below.
                let behind = (count - 1).min(STACK_CARDS - 1);
                let head_card = make(head_key, head)
                    .group(Some(GroupToggle {
                        count,
                        expanded: false,
                        roll: 0.0,
                    }))
                    .on_toggle(toggle_handler.clone());
                let next = group.cards.get(1).map(|(_, data)| {
                    let mut data = data.clone();
                    data.clickable = false;
                    notification_card(data)
                        .history(true)
                        .fill(CardFill::Translucent)
                });
                list = list.child(rect().key((&group.key, head_key)).child(CardStack {
                    head: head_card,
                    on_dismiss: Some(dismiss_of(head_key)),
                    next,
                    count,
                    behind,
                }));
            }
        }
        let empty = self.groups.iter().all(|group| group.cards.is_empty());
        // "Clear all" slides every card out together before they are removed.
        let leaving = use_tween_curve(
            if self.clearing {
                CARD_WIDTH + 12.0
            } else {
                0.0
            },
            if self.clearing { slide_ms(&tokens) } else { 0 },
            DeskMotion::NotificationEnter.curve(),
        );
        let body = if empty {
            // `NotificationHistoryPopup.qml` centres the text in the whole popup, which is the list's 56 px and 40 more: the
            // text sits 48 px down, 20 px under the middle of the 56 px this body takes.
            rect()
                .width(Size::px(CARD_WIDTH))
                .tw(
                    &tokens,
                    &[h(Dim::Box14), pt(Space::new(40.0, 40.0)), center()],
                )
                .child(DESK_TEXT.label_filled(
                    &tokens,
                    crate::tr!("ui-notification-empty"),
                    DeskPaint::Muted.color(&tokens),
                ))
                .into_element()
        } else {
            let sliding = rect()
                .offset_x(leaving)
                .on_sized(move |event: Event<SizedEventData>| {
                    content_height.set_if_modified(event.area.height())
                })
                .child(list);
            match self.max_height {
                Some(max) => {
                    // The bottom 64 px fade out while more of the list is below (`NotificationStack.qml:346-377`: a gradient
                    // mask, `bottomFade = min(1, (contentHeight - bottomInset - height - scrolled) / 64)`), on the glass look
                    // only (`layer.enabled: bottomFade > 0 && !Theme.softwareRendering`).
                    let (_, offset): (i32, i32) = controller.into();
                    let scrolled = (-offset).max(0) as f32;
                    let viewport = content_height().min(max);
                    let below = (content_height() - LIST_INSET - viewport - scrolled).max(0.0);
                    let strength = (below / BOTTOM_FADE).min(1.0);
                    let fade = (content_height() > max + 1.0
                        && !tokens.reduce_transparency
                        && strength > 0.0)
                        .then_some(EdgeFade {
                            top: 0.0,
                            top_strength: 0.0,
                            bottom: BOTTOM_FADE,
                            bottom_strength: strength,
                            bottom_shift: 0.0,
                        });
                    rect()
                        .width(Size::px(VIEWPORT_WIDTH))
                        .edge_fade(fade)
                        .child(
                            ScrollView::new_controlled(controller)
                                .width(Size::px(VIEWPORT_WIDTH))
                                .height(Size::auto())
                                .max_height(Size::px(max))
                                .show_scrollbar(true)
                                .wheel_steps(super::notification_list::notification_wheel_steps())
                                .wheel_glide(tokens.motion(WHEEL_MS), wheel_ease)
                                .child(sliding),
                        )
                        .into_element()
                }
                None => sliding.into_element(),
            }
        };
        let on_clear = self.on_clear.clone();
        rect()
            .component("NotificationHistory")
            .width(Size::px(CARD_WIDTH))
            .tw(&tokens, &[flex_col(), gap(Space::new(4.0, 4.0))])
            .child(body)
            .child(
                rect()
                    .width(Size::px(CARD_WIDTH))
                    .horizontal()
                    .tw(&tokens, &[justify(Align::End)])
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
