//! The notifications of an application, as the dock's app menu holds them: `DockNotifications.qml`, a `NotificationStack`
//! whose viewport is as tall as its cards (`Layout.preferredHeight: Math.min(Math.ceil(stackHeight), 320)`) and scrolls past
//! 320 px, so a long list is a viewport inside the menu and the menu does not grow with it.
//!
//! [`notification_list`] draws the cards of [`NotificationCard::in_menu`], 8 px apart (`Theme.gap`), in one viewport;
//! [`notification_list_height`] is the room that viewport takes, for a menu that has to know before the cards exist.
//!
//! While there is more under the fold, and the palette is not the flat one of software rendering, the viewport's bottom
//! 64 px fade out (`NotificationStack.qml:346-380`: a mask of the
//! viewport whose alpha runs from 1 at 64 px above the foot to `1 - bottomFade` at it, passed through `MultiEffect`'s
//! `smoothstep`). The engine has no mask layer, so the fade is the menu's own surface painted over the foot with the
//! alpha the mask takes away: the same picture on a surface that is opaque (flat), and on glass a surface laid over the
//! cards where the QML lets the surface itself show through them.

use freya::prelude::*;

use super::notification::{CardData, NotificationCard, menu_card_height};
use crate::component::ComponentName;
use crate::style::*;
use crate::surface::use_tokens;
use crate::wheel::{WheelStep, WheelSteps};

/// The wheel over a notification list or the history column: 160 px a notch, a touchpad's delta as it is
/// (`NotificationStack.qml:409`: `pixelDelta.y || angleDelta.y / 120 * 160`).
pub const NOTIFICATION_WHEEL: WheelStep = WheelStep::pixels(160.0);

/// [`NOTIFICATION_WHEEL`] as a scroll view's rule.
pub fn notification_wheel_steps() -> WheelSteps {
    WheelSteps {
        vertical: NOTIFICATION_WHEEL,
        ..WheelSteps::default()
    }
}

/// The tallest the list is before it scrolls (`DockNotifications.qml:35`).
pub const NOTIFICATION_LIST_MAX: f32 = 320.0;
/// The gap between cards (`Theme.gap`, `NotificationStack.qml:433`).
const GAP: f32 = 8.0;
/// How far above the foot the fade starts, and how many scrolled pixels under the fold make it whole
/// (`NotificationStack.qml:357,369`).
const FADE: f32 = 64.0;

/// How much of the content under the fold the mask has taken away at the foot, `bottomFade` (`NotificationStack.qml:369`):
/// 0 when the list is at its end, 1 when 64 px or more is still to come.
pub(crate) fn bottom_fade(natural: f32, height: f32, scrolled: f32) -> f32 {
    ((natural - height - scrolled) / FADE).clamp(0.0, 1.0)
}

/// The fraction of the cards still seen `at` (0 at the top of the fade, 1 at the foot) of a fade whose foot is `fade` strong:
/// the mask's alpha `1 - fade * at` through `smoothstep(0, 1, alpha)` (`maskThresholdMin: 0.5`, `maskSpreadAtMin: 1`).
pub(crate) fn seen(fade: f32, at: f32) -> f32 {
    let alpha = 1.0 - fade * at;
    alpha * alpha * (3.0 - 2.0 * alpha)
}

/// How tall the list of `cards` is when each is `width` wide: the cards and the gaps between them, at most `max`
/// ([`NOTIFICATION_LIST_MAX`] in the dock's menu). 0 for no cards.
pub fn notification_list_height(cards: &[CardData], width: f32, max: f32) -> f32 {
    natural_height(cards.iter().map(|data| menu_card_height(data, width))).min(max)
}

fn natural_height(heights: impl Iterator<Item = f32>) -> f32 {
    let (sum, count) = heights.fold((0.0, 0), |(sum, count), height| (sum + height, count + 1));
    if count == 0 {
        0.0
    } else {
        sum + GAP * (count - 1) as f32
    }
}

/// The list of `cards`, each under a key that follows it as others come and go, `width` wide. See the module.
pub fn notification_list(width: f32, cards: Vec<(u64, NotificationCard)>) -> NotificationList {
    NotificationList {
        width,
        max: NOTIFICATION_LIST_MAX,
        cards,
    }
}

/// See [`notification_list`].
#[derive(Clone, PartialEq)]
pub struct NotificationList {
    width: f32,
    max: f32,
    cards: Vec<(u64, NotificationCard)>,
}

impl NotificationList {
    /// The tallest the list is before it scrolls; [`NOTIFICATION_LIST_MAX`] by default.
    pub fn max_height(mut self, max: f32) -> Self {
        self.max = max;
        self
    }

    /// The height the list takes.
    pub fn height(&self) -> f32 {
        natural_height(self.cards.iter().map(|(_, card)| card.menu_height())).min(self.max)
    }
}

impl NotificationList {
    /// The fade over the foot: the menu's surface, clear at 64 px above the foot and as strong as the mask is weak at it.
    fn fade(&self, tokens: &crate::theme::Tokens, fade: f32, height: f32) -> Rect {
        let surface = DeskPaint::Popup.color(tokens);
        let reach = FADE.min(height);
        let gradient = (0..=8).fold(LinearGradient::new().angle(0.0), |gradient, step| {
            let at = step as f32 / 8.0;
            let alpha = (1.0 - seen(fade, at)) * f32::from(surface.a());
            gradient.stop(GradientStop::new(
                surface.with_a(alpha.round() as u8),
                at * 100.0,
            ))
        });
        gradient_fill(
            rect()
                .position(Position::new_absolute().bottom(0.0).left(0.0))
                .layer(Layer::Relative(1))
                .interactive(false)
                .width(Size::px(self.width))
                .height(Size::px(reach)),
            gradient,
        )
    }
}

impl Component for NotificationList {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let natural = natural_height(self.cards.iter().map(|(_, card)| card.menu_height()));
        let height = natural.min(self.max);
        let scroll = use_scroll_controller(ScrollConfig::default);
        let (_, offset) = scroll.into();
        // Software rendering (the flat palette) has no mask (`layer.enabled: bottomFade > 0 && !Theme.softwareRendering`).
        let fade = if tokens.reduce_transparency {
            0.0
        } else {
            bottom_fade(natural, height, (-offset).max(0) as f32)
        };
        let column = rect()
            .width(Size::px(self.width))
            .tw(&tokens, &[flex_col(), gap(Space::new(GAP, GAP))])
            .children(self.cards.iter().map(|(key, card)| {
                rect()
                    .key(*key)
                    .width(Size::px(self.width))
                    .child(card.clone())
                    .into_element()
            }));
        let body = if natural > self.max + 0.5 {
            ScrollView::new_controlled(scroll)
                .width(Size::px(self.width))
                .height(Size::px(height))
                .show_scrollbar(true)
                .wheel_steps(notification_wheel_steps())
                .child(column)
                .into_element()
        } else {
            column.into_element()
        };
        rect()
            .component("NotificationList")
            .width(Size::px(self.width))
            .height(Size::px(height))
            .tw(&tokens, &[clip()])
            .child(body)
            .maybe(fade > 0.0, |list| {
                list.child(self.fade(&tokens, fade, height))
            })
    }
}
