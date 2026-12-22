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
