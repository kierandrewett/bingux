//! The popups the bar owns: the calendar, the metrics, the More list and the keyboard menu, each a card on the overlay band
//! that opens under its control, closes on Escape, on an outside click or when the control is pressed again, and tells the other
//! plugins when it opens and closes.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use bingux_shell_host::embed::{EmbedContent, menu_look};
use bingux_shell_host::{
    Attach, Caps, Content, Cursor, Curve, Damage, Frame, Hooks, Input, PopupId, PopupMotion,
    PopupSpec, Rect, Waker,
};
use bingux_shell_panes::tooltip::Place;
use bingux_ui::desktop::{desktop_scope, flat_desktop_scope};
use bingux_ui::embed::Appearance;
use bingux_ui::embed::view::*;
use bingux_ui::prelude::use_tokens;
use bingux_ui::style::desktop::space;
use bingux_ui::style::{Desk, DeskPaint, Paint, Tw, bg, clip, p};

use crate::layout::{self, Align};
use crate::model::Panel;

/// How a card appears and goes: it fades in over 160 ms while it grows from 0.9 about the middle of its top edge, and fades out over
/// 120 ms, all along out cubic (`ShellPopup.qml:141-169`, `Theme.popupOpenMotion`, `popupCloseMotion`, `popupInitialScale`).
pub fn card_motion() -> PopupMotion {
    PopupMotion {
        seconds: 0.16,
        curve: Curve::OutCubic,
        slide: 0.0,
        close: Some((0.12, Curve::OutCubic)),
    }
}

/// The tokens a card's tree reads: the shell's palette, or the flat palette (every fill opaque) when the renderer cannot blur, as
/// the bar does (`Theme.softwareRendering`). A card that kept the glass palette there would show the picture behind it, sharp.
pub fn scoped(root: impl Into<Element>, flat: bool) -> Element {
    if flat {
        flat_desktop_scope(root).into_element()
    } else {
        desktop_scope(root).into_element()
    }
}

/// A host-drawn card around `content`: the translucent fill 1 px inside the edge, clipped to the corners.
///
/// The card is a component, so it reads the tokens of the scope it sits in ([`scoped`]) when it renders. A function that called
/// `use_tokens` here would run where the caller builds the tree, outside the scope the caller wraps it in, and take the window's
/// glass palette whatever scope was asked for.
pub fn card(content: impl IntoElement) -> Element {
    CardFrame {
        content: content.into_element(),
    }
    .into_element()
}

#[derive(PartialEq)]
struct CardFrame {
    content: Element,
}

impl Component for CardFrame {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        rect().expanded().tw(&tokens, &[p(space::EDGE)]).child(
            rect()
                .expanded()
                .tw(&tokens, &[clip(), bg(Paint::Desk(DeskPaint::Popup))])
                .child(self.content.clone()),
        )
    }
}

/// What the plugin does when the open card changes.
pub trait Notify {
    /// A card of `panel` is up (its owner says so to the other plugins).
    fn opened(&self, panel: Panel);
    /// The card of `panel` is gone.
    fn closed(&self, panel: Panel);
}

struct Open {
    panel: Panel,
    id: PopupId,
    /// Where the card's top left is, in global logical pixels.
    origin: (f64, f64),
    /// The control the card hangs from, in global logical pixels.
    anchor: Rect,
}

/// The card that is up, if any.
pub struct Popups {
    place: RefCell<Option<Place>>,
    open: RefCell<Option<Open>>,
    notify: Rc<dyn Notify>,
}

/// What one card is made of.
pub struct Card {
    pub panel: Panel,
    pub name: &'static str,
    pub anchor: Rect,
    pub size: (f64, f64),
    pub align: Align,
    pub root: Box<dyn Fn() -> Element>,
    /// Whether the card takes the keyboard (the calendar and menus do).
    pub keyboard: bool,
    /// Asked when Escape is pressed: `true` when the card used it (a picker went back a level), else the card closes.
    pub on_escape: Option<Rc<dyn Fn() -> bool>>,
}

impl Popups {
    pub fn new(notify: Rc<dyn Notify>) -> Rc<Self> {
        Rc::new(Self {
            place: RefCell::default(),
            open: RefCell::default(),
            notify,
        })
    }

    pub fn place(&self, place: Place) {
        *self.place.borrow_mut() = Some(place);
    }

    /// The output the bar is on, in global logical pixels.
    pub fn output(&self) -> Option<Rect> {
        self.place.borrow().as_ref().map(Place::output_rect)
    }

    /// Where the open card's top left is, in global logical pixels.
    pub fn origin(&self) -> Option<(f64, f64)> {
        self.open.borrow().as_ref().map(|open| open.origin)
    }

    /// Whether `panel`'s card is up.
    pub fn is_open(&self, panel: Panel) -> bool {
        self.open
            .borrow()
            .as_ref()
            .is_some_and(|open| open.panel == panel)
    }

    /// Opens `card`, or closes it when it is the one that is up. Any other card of the bar closes first.
    pub fn toggle(self: &Rc<Self>, card: Card) {
        if self.is_open(card.panel) {
            self.close();
            return;
        }
        self.close();
        self.show(card);
    }

    fn show(self: &Rc<Self>, card: Card) {
        let Some(place) = self.place.borrow().clone() else {
            return;
        };
        let rect = layout::popup_rect(place.output_rect(), card.anchor, card.align, card.size);
        let mut spec = PopupSpec::new("bingux-bar-popup", card.anchor, (rect.width, rect.height));
        spec.rect = Some(rect);
        spec.motion = Some(card_motion());
        spec.zoom_from = Some(f64::from(Desk::POPUP_INITIAL_SCALE));
        spec.keyboard = card.keyboard;
        spec.close_on_escape = false;
        let panel = card.panel;
        let this = Rc::clone(self);
        spec.hooks = Hooks {
            on_open: None,
            on_dismiss: Some(Rc::new({
                let this = Rc::clone(&this);
                move || this.forget(panel)
            })),
            ..Hooks::default()
        };
        let root = card.root;
        let escape = Rc::clone(self);
        let handled = card.on_escape;
        let flat = !place.handle.caps().program;
        let mut inner = EmbedContent::new(
            move || scoped(root(), flat),
            (rect.width as f32, rect.height as f32),
            1.0,
            Appearance::default(),
        );
        // The card's chrome follows the desktop's scheme and accent while it is up.
        inner.follow_look(menu_look);
        spec.look = inner.look(&place.handle.caps());
        let content = Keyed {
            inner,
            on_escape: Box::new(move || {
                if !handled.as_ref().is_some_and(|handled| handled()) {
                    escape.close();
                }
            }),
        };
        let id = place.handle.open_popup(spec, Box::new(content));
        *self.open.borrow_mut() = Some(Open {
            panel,
            id,
            origin: (rect.x, rect.y),
            anchor: card.anchor,
        });
        self.notify.opened(panel);
    }

    /// The card went by itself (an outside click): the host closes it, the bar only forgets it.
    fn forget(&self, panel: Panel) {
        let gone = self.open.borrow_mut().take();
        if gone.is_some_and(|open| open.panel == panel) {
            self.notify.closed(panel);
        }
    }

    /// Closes the card that is up.
    pub fn close(&self) {
        let Some(open) = self.open.borrow_mut().take() else {
            return;
        };
        if let Some(place) = self.place.borrow().as_ref() {
            place.handle.close_popup(open.id);
        }
        self.notify.closed(open.panel);
    }

    /// Gives the open card of `panel` the size `size_for` makes of the room under its control, keeping it where it hangs.
    pub fn resize(&self, panel: Panel, size_for: impl FnOnce(f64) -> (f64, f64)) {
        let open = self.open.borrow();
        let Some(open) = open.as_ref().filter(|open| open.panel == panel) else {
            return;
        };
        let place = self.place.borrow();
        let Some(place) = place.as_ref() else {
            return;
        };
        let room = layout::max_popup_height(place.output_rect(), open.anchor);
        place.handle.resize_popup(open.id, size_for(room));
    }
}

/// A content that hears Escape.
struct Keyed {
    inner: EmbedContent,
    on_escape: Box<dyn Fn()>,
}

impl Content for Keyed {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        self.inner.resize(width, height, scale, caps);
    }

    fn input(&mut self, input: &Input) {
        if let Input::Key {
            key,
            pressed: true,
            repeat: false,
            ..
        } = input
            && key == "Escape"
        {
            (self.on_escape)();
            return;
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
        self.inner.render(frame)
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
