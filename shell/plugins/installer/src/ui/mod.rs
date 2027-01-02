//! The tree of the card: the page that is on show, drawn from the wizard.
//!
//! The tree holds no state of the wizard. What a person did in it goes to the wizard as a [`Msg`] in a [`Bus`], and the wizard's
//! answer comes back as a new [`View`]. A few controls keep what is theirs alone (the time zone map's hover, a field that only
//! tries a keyboard layout, the progress sweep).

use std::cell::RefCell;
use std::rc::Rc;

use bingux_shell_host::LateWaker;
use bingux_shell_host::embed::EmbedContent;
use bingux_ui::desktop::{
    ChromeDraw, KioskEvent, KioskMetrics, desktop_scope, flat_desktop_scope, kiosk_card,
    kiosk_page_stack,
};
use bingux_ui::embed::Shared;
use bingux_ui::embed::view::*;
use bingux_ui::surface::use_tokens;
use bingux_ui::theme::Tokens;

use crate::wizard::{Msg, Page, Wizard};

mod disk;
mod intro;
mod run;
mod setup;
mod zone;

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
        std::mem::take(&mut self.waiting.borrow_mut())
    }
}

impl PartialEq for Bus {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.waiting, &other.waiting)
    }
}

/// What the tree draws: the wizard as it is, the card's place, and whether the renderer draws blur (`flat` is the palette of one
/// that does not).
#[derive(Clone)]
pub struct View {
    /// Counts the changes, so that a view is the same view when nothing changed.
    pub serial: u64,
    pub wizard: Rc<Wizard>,
    pub metrics: KioskMetrics,
    pub flat: bool,
}

impl PartialEq for View {
    fn eq(&self, other: &Self) -> bool {
        self.serial == other.serial && self.metrics == other.metrics && self.flat == other.flat
    }
}

/// What a page is built from.
pub struct Cx {
    pub w: Rc<Wizard>,
    pub ui: f32,
    pub bus: Bus,
    pub tokens: Tokens,
    pub metrics: KioskMetrics,
}

impl Cx {
    /// `round(px * ui)`: a size at the card's scale.
    pub fn sc(&self, px: f32) -> f32 {
        (px * self.ui).round()
    }

    /// The width of the body of a page whose body is the whole width, less the room of its scroll bar: what the page's columns share.
    pub fn content_width(&self) -> f32 {
        self.metrics.inner().0 - bingux_ui::desktop::kiosk_gutter(self.ui)
    }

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

/// A column of `gap` px between its children, as wide as its parent.
pub fn column(gap: f32) -> Rect {
    rect()
        .width(Size::fill())
        .direction(Direction::Vertical)
        .spacing(gap)
}

/// A row of `gap` px between its children, as wide as its parent.
pub fn row(gap: f32) -> Rect {
    rect()
        .width(Size::fill())
        .direction(Direction::Horizontal)
        .spacing(gap)
}

/// Room of `px` px under or beside what comes before.
pub fn space(px: f32) -> Rect {
    rect().width(Size::px(px)).height(Size::px(px))
}

/// The gap `Theme.gap`.
pub const GAP: f32 = 8.0;

/// The page that is on show.
fn page(cx: &Cx) -> Element {
    match cx.w.page {
        Page::Welcome => intro::welcome(cx),
        Page::Keyboard => intro::keyboard(cx),
        Page::Network => intro::network(cx),
        Page::Hostname => intro::hostname(cx),
        Page::Timezone => zone::timezone(cx),
        Page::Disk => disk::disk(cx),
        Page::Partitions => disk::partitions(cx),
        Page::Storage => setup::storage(cx),
        Page::Account => setup::account(cx),
        Page::Summary => run::summary(cx),
        Page::Progress => run::progress(cx),
        Page::Finished => run::finished(cx),
        Page::Error => run::error(cx),
    }
}

/// The tree's root: the card with the page in it.
#[derive(PartialEq)]
struct Root {
    view: View,
    bus: Bus,
}

impl Component for Root {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let view = &self.view;
        let wizard = Rc::clone(&view.wizard);
        let cx = Cx {
            w: Rc::clone(&wizard),
            ui: view.metrics.ui_scale(),
            bus: self.bus.clone(),
            tokens,
            metrics: view.metrics,
        };
        let chrome = wizard.chrome();
        let stack = kiosk_page_stack(wizard.page.id(), wizard.forward, page(&cx));
        let bus = self.bus.clone();
        let on_event = move |event: KioskEvent| {
            bus.push(match event {
                KioskEvent::Back => Msg::Back,
                KioskEvent::Primary => Msg::Primary,
                KioskEvent::Secondary => Msg::Secondary,
            });
        };
        kiosk_card(view.metrics, chrome, stack, on_event).draw(ChromeDraw::Host)
    }
}

/// The root of the card, in the desktop's palette (flat or glass), reading the view.
pub fn root(view: Shared<View>, bus: Bus) -> Element {
    let seen = view.use_value();
    let flat = seen.flat;
    let root = Root { view: seen, bus }.into_element();
    if flat {
        flat_desktop_scope(root).into_element()
    } else {
        desktop_scope(root).into_element()
    }
}

/// The content over a root that reads `view`.
pub fn content_for(view: &Shared<View>, bus: &Bus, size: (f32, f32), scale: f64) -> EmbedContent {
    let (view, bus) = (view.clone(), bus.clone());
    EmbedContent::new(
        move || root(view.clone(), bus.clone()),
        size,
        scale,
        bingux_ui::embed::Appearance::default(),
    )
}
