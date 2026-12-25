//! What the toasts and the history centre draw: the roots of the embed contents, and the content that tells the hub how
//! tall its card turned out.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use bingux_shell_host::embed::EmbedContent;
use bingux_shell_host::{Attach, Caps, Content, Cursor, Damage, Frame, Input, Waker};
use bingux_ui::desktop::{
    CardAction, CardData, ChromeDraw, HistoryGroup, Swipe, desktop_scope, flat_desktop_scope,
    notification_card, notification_history,
};
use bingux_ui::embed::Shared;
use bingux_ui::embed::view::*;

use crate::model::{Entry, large_image};

/// How far the column's bottom edge fades while more of it is below (`NotificationStack.qml:357`: 64 px).
pub const COLUMN_FADE: f64 = 64.0;

/// A card's share of the column's bottom fade: `(shift, strength)` for the card whose top is `top` and whose height is `height`
/// in a viewport that ends at `viewport_bottom` (all on the output), when `strength` (`0.0` to `1.0`) of the edge fades.
/// A card that ends above the ramp, which spans the viewport's last [`COLUMN_FADE`] px, has none.
pub fn column_fade(
    top: f64,
    height: f64,
    viewport_bottom: f64,
    strength: f64,
) -> Option<(f32, f32)> {
    let bottom = top + height;
    if strength <= 0.0 || bottom <= viewport_bottom - COLUMN_FADE || top >= viewport_bottom {
        return None;
    }
    Some(((bottom - viewport_bottom) as f32, strength.min(1.0) as f32))
}

/// What a card asks of the hub.
#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Hover(String, bool),
    Activate(String),
    Dismiss(String),
    Action(String, String),
    Toggle(String),
    Swipe(String, Swipe),
    Clear,
}

/// Where commands go.
pub type Sink = Rc<dyn Fn(Cmd)>;

/// The card data of an entry. `clickable` is whether a click on the card does something: the sender's default action, or a
/// window of the application to raise, or the application to start.
pub fn card_data(entry: &Entry, clickable: bool) -> CardData {
    CardData {
        app_name: if entry.app_name.is_empty() {
            entry.desktop_entry.clone()
        } else {
            entry.app_name.clone()
        },
        icon: entry.app_icon.clone(),
        summary: entry.summary.clone(),
        body: entry.body.clone(),
        time: crate::clock::hours_minutes(entry.received_ms),
        time_spoken: crate::clock::spoken(entry.received_ms),
        image: entry
            .image
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned()),
        large_image: large_image(&entry.app_name, &entry.summary, &entry.desktop_entry),
        actions: entry
            .actions
            .iter()
            .map(|a| CardAction {
                key: a.key.clone(),
                label: a.label.clone(),
            })
            .collect(),
        clickable,
    }
}

/// What a toast shows.
#[derive(Clone, Debug, PartialEq)]
pub struct ToastView {
    pub key: String,
    pub data: CardData,
    pub elapsed: Option<f32>,
    pub offset: f32,
    pub flat: bool,
    /// This card's share of the column's bottom fade (`NotificationStack.qml:346-377`): how far the viewport's bottom edge is above
    /// the card's own (negative: below it) and how much of the edge fades, `0.0` to `1.0`. `None` when the card is clear of it.
    pub fade: Option<(f32, f32)>,
}

/// What the history centre shows.
#[derive(Clone, Debug, PartialEq)]
pub struct HistoryView {
    pub groups: Vec<HistoryGroup>,
    /// The tallest the list grows, with the room under its last card, before it scrolls; 0 for no limit.
    pub max_list: f32,
    /// "Clear all" was pressed: the cards slide out before they are removed.
    pub clearing: bool,
    pub flat: bool,
}

fn scoped(flat: bool, element: impl IntoElement) -> Element {
    let element = element.into_element();
    if flat {
        flat_desktop_scope(element).into_element()
    } else {
        desktop_scope(element).into_element()
    }
}

/// The root of a toast: one card, its look drawn by the host.
pub fn toast_root(
    view: Shared<ToastView>,
    sink: Sink,
    height: Rc<Cell<f32>>,
) -> impl Fn() -> Element {
    move || {
        let v = view.use_value();
        let key = |s: &str| s.to_owned();
        let (hover, activate, dismiss, action, swipe) = (
            sink.clone(),
            sink.clone(),
            sink.clone(),
            sink.clone(),
            sink.clone(),
        );
        let (k1, k2, k3, k4, k5) = (
            key(&v.key),
            key(&v.key),
            key(&v.key),
            key(&v.key),
            key(&v.key),
        );
        let height = height.clone();
        let card = notification_card(v.data.clone())
            .draw(ChromeDraw::Host)
            .expiry(v.elapsed)
            .offset(v.offset)
            .on_hover(move |inside: bool| hover(Cmd::Hover(k1.clone(), inside)))
            .on_activate(move |()| activate(Cmd::Activate(k2.clone())))
            .on_dismiss(move |()| dismiss(Cmd::Dismiss(k3.clone())))
            .on_action(move |id: String| action(Cmd::Action(k4.clone(), id)))
            .on_swipe(move |s: Swipe| swipe(Cmd::Swipe(k5.clone(), s)));
        scoped(
            v.flat,
            rect()
                .width(Size::fill())
                .height(Size::auto())
                .on_sized(move |event: Event<SizedEventData>| {
                    height.set(event.area.height());
                })
                .edge_fade(v.fade.map(|(shift, strength)| EdgeFade {
                    top: 0.0,
                    top_strength: 0.0,
                    bottom: COLUMN_FADE as f32,
                    bottom_strength: strength,
                    bottom_shift: shift,
                }))
                .child(card),
        )
    }
}

/// The root of the history centre.
pub fn history_root(
    view: Shared<HistoryView>,
    sink: Sink,
    height: Rc<Cell<f32>>,
) -> impl Fn() -> Element {
    move || {
        let v = view.use_value();
        let (activate, dismiss, action, toggle, clear) = (
            sink.clone(),
            sink.clone(),
            sink.clone(),
            sink.clone(),
            sink.clone(),
        );
        let height = height.clone();
        let list = notification_history(v.groups.clone())
            .max_height((v.max_list > 0.0).then_some(v.max_list))
            .clearing(v.clearing)
            .on_activate(move |key: String| activate(Cmd::Activate(key)))
            .on_dismiss(move |key: String| dismiss(Cmd::Dismiss(key)))
            .on_action(move |(key, id): (String, String)| action(Cmd::Action(key, id)))
            .on_toggle(move |key: String| toggle(Cmd::Toggle(key)))
            .on_clear(move |()| clear(Cmd::Clear));
        scoped(
            v.flat,
            rect()
                .width(Size::fill())
                .height(Size::auto())
                .padding(Gaps::new(8.0, 12.0, 12.0, 12.0))
                .on_sized(move |event: Event<SizedEventData>| {
                    height.set(event.area.height());
                })
                .child(list),
        )
    }
}

/// What a content does with a key it hears.
pub type KeyHandler = Box<dyn Fn(&str)>;

/// A content that reports how tall its tree turned out each time it paints, and what keys and pointer events it heard.
pub struct Measured {
    pub inner: EmbedContent,
    pub height: Rc<Cell<f32>>,
    pub reported: f32,
    pub on_height: Box<dyn Fn(f32)>,
    pub on_key: Option<KeyHandler>,
    pub wheel: Wheel,
}

/// What a content does with the wheel.
pub enum Wheel {
    /// The tree scrolls by it.
    Tree,
    /// The tree scrolls by `factor` times as much: a notch moves it as far as the QML's list did.
    Scaled(f64),
    /// The caller scrolls something else (the stack of toasts) by the vertical delta, and the tree does not hear it.
    Taken(Box<dyn Fn(f64)>),
}

impl Content for Measured {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        self.inner.resize(width, height, scale, caps);
    }

    fn input(&mut self, input: &Input) {
        if let Input::Scroll { x, y, dx, dy } = input {
            match &self.wheel {
                Wheel::Tree => {}
                Wheel::Scaled(factor) => {
                    self.inner.input(&Input::Scroll {
                        x: *x,
                        y: *y,
                        dx: dx * factor,
                        dy: dy * factor,
                    });
                    return;
                }
                Wheel::Taken(take) => {
                    take(*dy);
                    return;
                }
            }
        }
        if let (
            Some(on_key),
            Input::Key {
                key,
                pressed: true,
                repeat: false,
                ..
            },
        ) = (&self.on_key, input)
        {
            on_key(key);
        }
        self.inner.input(input);
    }

    fn tick(&mut self, now: Instant) {
        self.inner.tick(now);
    }

    fn next_frame_due(&self) -> Option<Instant> {
        self.inner.next_frame_due()
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        let damage = self.inner.render(frame);
        let measured = self.height.get();
        if measured > 0.0 && (measured - self.reported).abs() > 0.5 {
            self.reported = measured;
            (self.on_height)(measured);
        }
        damage
    }

    fn cursor(&self) -> Cursor {
        self.inner.cursor()
    }

    fn label(&self) -> String {
        self.inner.label()
    }

    fn motion_ended(&mut self, property: &str, completed: bool) {
        self.inner.motion_ended(property, completed);
    }

    fn attached(&mut self, attach: &Attach) {
        self.inner.attached(attach);
    }

    fn set_waker(&mut self, waker: Waker) {
        self.inner.set_waker(waker);
    }

    fn wants_keyboard(&self) -> bool {
        self.inner.wants_keyboard()
    }
}

#[cfg(test)]
mod fade_tests {
    use super::*;

    /// Two stacked 100 px cards in a viewport that ends at 400, with the column going on below: the card whose bottom is 20 px past
    /// the viewport's edge draws the whole ramp's end below its own picture, and the one above it, ending at 280, is clear.
    #[test]
    fn each_card_of_a_column_draws_its_share_of_the_columns_fade() {
        let upper = column_fade(180.0, 100.0, 400.0, 1.0);
        let lower = column_fade(290.0, 100.0, 400.0, 1.0);
        assert_eq!(
            upper, None,
            "ends at 280, above the ramp that begins at 336"
        );
        assert_eq!(
            lower,
            Some((-10.0, 1.0)),
            "ends at 390: the viewport's edge is 10 px below its own"
        );
        let straddling = column_fade(350.0, 100.0, 400.0, 0.5);
        assert_eq!(
            straddling,
            Some((50.0, 0.5)),
            "cut by the viewport 50 px up"
        );
    }

    #[test]
    fn a_column_with_nothing_below_does_not_fade_and_a_card_past_the_edge_is_not_drawn() {
        assert_eq!(column_fade(350.0, 100.0, 400.0, 0.0), None);
        assert_eq!(column_fade(400.0, 100.0, 400.0, 1.0), None);
    }
}
