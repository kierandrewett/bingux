//! The notifications of an application, as the dock's app menu holds them: `DockNotifications.qml`, a `NotificationStack`
//! whose viewport is as tall as its cards (`Layout.preferredHeight: Math.min(Math.ceil(stackHeight), 320)`) and scrolls past
//! 320 px, so a long list is a viewport inside the menu and the menu does not grow with it.
//!
//! [`notification_list`] draws the cards of [`NotificationCard::in_menu`], 8 px apart (`Theme.gap`), in one viewport;
//! [`notification_list_height`] is the room that viewport takes, for a menu that has to know before the cards exist.

use freya::prelude::*;

use super::notification::{CardData, NotificationCard, menu_card_height};
use crate::component::ComponentName;
use crate::style::*;
use crate::surface::use_tokens;

/// The tallest the list is before it scrolls (`DockNotifications.qml:35`).
pub const NOTIFICATION_LIST_MAX: f32 = 320.0;
/// The gap between cards (`Theme.gap`, `NotificationStack.qml:433`).
const GAP: f32 = 8.0;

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

impl Component for NotificationList {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let natural = natural_height(self.cards.iter().map(|(_, card)| card.menu_height()));
        let height = natural.min(self.max);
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
            ScrollView::new()
                .width(Size::px(self.width))
                .height(Size::px(height))
                .show_scrollbar(true)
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
    }
}
