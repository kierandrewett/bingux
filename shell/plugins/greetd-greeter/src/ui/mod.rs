//! The tree of the greeter: the backdrop on every output and, on the primary one, the compact kiosk card with the page that is on
//! show, drawn from the [`Greeter`].
//!
//! The tree holds no state of the greeter. What a person did in it goes to the greeter as a [`Msg`] in a [`Bus`], and the greeter's
//! answer comes back as a new [`View`]. The fields keep only what is theirs alone: the text being typed, and the shake.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use bingux_shell_host::LateWaker;
use bingux_shell_host::embed::EmbedContent;
use bingux_ui::desktop::{
    ChromeDraw, KioskEvent, KioskMetrics, desktop_scope, flat_desktop_scope, kiosk_backdrop,
    kiosk_card, kiosk_page_stack,
};
use bingux_ui::embed::Shared;
use bingux_ui::embed::view::*;

use crate::greeter::{Greeter, Msg, Page};

mod pages;

/// The height of the card's body (`KioskScreen.cardBodyHeight` in `GreeterScreen.qml:46`).
pub const BODY_HEIGHT: f32 = 232.0;

/// Where the tree's messages wait for the next turn of the plugin.
#[derive(Clone, Default)]
pub struct Bus {
    waiting: Rc<RefCell<Vec<Msg>>>,
    waker: LateWaker,
}

impl Bus {
    /// A bus that asks the shell for a turn when a message is pushed: the tree pushes while it handles input, after the turn that
    /// would take the message has already run, and nothing else may be due.
    pub fn waking(waker: LateWaker) -> Self {
        Self {
            waiting: Rc::default(),
            waker,
        }
    }

    pub fn push(&self, message: Msg) {
        self.waiting.borrow_mut().push(message);
        self.waker.wake();
    }

    pub fn take(&self) -> Vec<Msg> {
        std::mem::take(&mut *self.waiting.borrow_mut())
    }
}

impl PartialEq for Bus {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.waiting, &other.waiting)
    }
}

/// What the card draws: the greeter as it is, the card's place, and whether the renderer draws blur (`flat` is the palette of one
/// that does not).
#[derive(Clone)]
pub struct View {
    /// Counts the changes, so that a view is the same view when nothing changed.
    pub serial: u64,
    pub greeter: Rc<Greeter>,
    pub metrics: KioskMetrics,
    pub flat: bool,
}

impl PartialEq for View {
    fn eq(&self, other: &Self) -> bool {
        self.serial == other.serial && self.metrics == other.metrics && self.flat == other.flat
    }
}

/// What the backdrop of an output draws: the picture and the palette. It changes only when the picture does, so that a prompt or a
/// status does not draw the picture again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Backdrop {
    pub picture: Option<PathBuf>,
    pub pre_blurred: bool,
    pub flat: bool,
}

/// What a page is built from.
pub struct Cx {
    pub g: Rc<Greeter>,
    pub bus: Bus,
}

impl Cx {
    /// A handler that sends `message`.
    pub fn send(&self, message: Msg) -> EventHandler<()> {
        let bus = self.bus.clone();
        EventHandler::new(move |()| bus.push(message.clone()))
    }

    /// A handler that sends the message `make` builds from what the control reports.
    pub fn send_with<T: 'static>(&self, make: impl Fn(T) -> Msg + 'static) -> EventHandler<T> {
        let bus = self.bus.clone();
        EventHandler::new(move |value: T| bus.push(make(value)))
    }
}

/// The page that is on show.
fn page(cx: &Cx) -> Element {
    match cx.g.pages.current {
        Page::Login => pages::login(cx),
        Page::Accounts => pages::accounts(cx),
        Page::Sessions => pages::sessions(cx),
    }
}

/// The card's tree: the card with the page in it.
#[derive(PartialEq)]
struct CardRoot {
    view: View,
    bus: Bus,
}

impl Component for CardRoot {
    fn render(&self) -> impl IntoElement {
        let greeter = Rc::clone(&self.view.greeter);
        let cx = Cx {
            g: Rc::clone(&greeter),
            bus: self.bus.clone(),
        };
        let stack = kiosk_page_stack(greeter.pages.current.id(), greeter.pages.forward, page(&cx));
        let bus = self.bus.clone();
        let on_event = move |event: KioskEvent| {
            bus.push(match event {
                KioskEvent::Back => Msg::Back,
                KioskEvent::Primary => Msg::Primary,
                KioskEvent::Secondary => Msg::Secondary,
            });
        };
        kiosk_card(self.view.metrics, greeter.chrome(), stack, on_event).draw(ChromeDraw::Host)
    }
}

/// The root of the card, in the desktop's palette (flat or glass), reading the view.
pub fn card_root(view: Shared<View>, bus: Bus) -> Element {
    let seen = view.use_value();
    let flat = seen.flat;
    let root = CardRoot { view: seen, bus }.into_element();
    if flat {
        flat_desktop_scope(root).into_element()
    } else {
        desktop_scope(root).into_element()
    }
}

/// The content over a card root that reads `view`.
pub fn card_for(view: &Shared<View>, bus: &Bus, size: (f32, f32), scale: f64) -> EmbedContent {
    let (view, bus) = (view.clone(), bus.clone());
    EmbedContent::new(
        move || card_root(view.clone(), bus.clone()),
        size,
        scale,
        bingux_ui::embed::Appearance::default(),
    )
}

/// The backdrop of one output: the tint, the picture blurred (or the blurred copy as it is) and the scrim, as large as the output.
#[derive(PartialEq)]
struct BackdropRoot {
    backdrop: Backdrop,
    size: (u32, u32),
}

impl Component for BackdropRoot {
    fn render(&self) -> impl IntoElement {
        let metrics = KioskMetrics::compact(
            (self.size.0 as f32, self.size.1 as f32),
            0.0,
            BODY_HEIGHT,
        );
        kiosk_backdrop(metrics)
            .picture(self.backdrop.picture.clone())
            .pre_blurred(self.backdrop.pre_blurred)
            .draw(ChromeDraw::Tree)
    }
}

/// The root of a backdrop, in the palette the backdrop says.
pub fn backdrop_root(backdrop: Shared<Backdrop>, size: Shared<(u32, u32)>) -> Element {
    let seen = backdrop.use_value();
    let flat = seen.flat;
    let root = BackdropRoot {
        backdrop: seen,
        size: size.use_value(),
    }
    .into_element();
    if flat {
        flat_desktop_scope(root).into_element()
    } else {
        desktop_scope(root).into_element()
    }
}

/// The content over a backdrop root.
pub fn backdrop_for(
    backdrop: &Shared<Backdrop>,
    size: &Shared<(u32, u32)>,
    first: (f32, f32),
    scale: f64,
) -> EmbedContent {
    let (backdrop, size) = (backdrop.clone(), size.clone());
    EmbedContent::new(
        move || backdrop_root(backdrop.clone(), size.clone()),
        first,
        scale,
        bingux_ui::embed::Appearance::default(),
    )
}
