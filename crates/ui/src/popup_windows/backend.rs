//! The seam between popups and the windowing system.
//!
//! [`PopupBackend`] is what the library needs: open a window against a parent, resize it, close
//! it, and hear back when it exists, when it was refused and when the compositor dismissed it.
//! [`WaylandBackend`](super::wayland::WaylandBackend) does it with Freya windows made as
//! `xdg_popup`s (feature `winit`); a host with surfaces of its own implements the trait
//! ([`embed`](crate::embed)); [`FakeBackend`] records the calls and lets a test play the
//! compositor.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use freya::prelude::*;

use super::place::PopupRequest;
use super::{MARGIN, PopupContent};

/// Names one popup to the backend that opened it.
pub type Token = u64;

/// What happens to a popup that the panel it came from has to hear about.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PopupEvent {
    /// The surface exists and is showing.
    Ready,
    /// The host would not make it. The content is drawn in the opener's own surface instead.
    Refused,
    /// The host took it away: a press elsewhere, the parent unmapped, another grab. The opener
    /// closes the menu.
    Dismissed,
}

/// What a popup is a popup of.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Parent {
    /// A root of the host: its anchor is in that root's coordinates. The number is the id the
    /// host gave the root ([`EmbedRoot::id`](crate::embed::EmbedRoot::id) for an embed root).
    Window(u64),
    /// Another popup: its anchor is in that popup's card coordinates.
    Popup(Token),
}

/// Everything a backend needs to make one popup: where it goes, what it is a popup of, how to
/// draw its content, and how to tell its opener what became of it.
pub struct OpenRequest {
    pub(crate) placement: PopupRequest,
    pub(crate) parent: Parent,
    pub(crate) content: PopupContent,
    /// What the popup's tree reads: the contexts visible where the popup was asked for.
    pub(crate) contexts: ContextSnapshot,
    /// Added to a pointer position of the popup to get one in the opener's coordinates.
    pub(crate) origin: (f32, f32),
    pub(crate) on_event: Rc<dyn Fn(PopupEvent)>,
    /// The backend's [`gutter`](PopupBackend::gutter) when the popup was asked for.
    pub(crate) gutter: f32,
    /// Wakes the host of the root that opened the popup. What a popup's rows write (a highlight,
    /// a page) is state of the opener, whose host would not otherwise know it has something to
    /// draw; the popup's root calls this when it has had input.
    pub(crate) opener_wake: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
}

impl OpenRequest {
    /// Where the popup goes. `placement().anchor` is in the coordinates of [`parent`](Self::parent)
    /// (logical pixels); `size` is the card, without the gutter of [`PopupBackend::gutter`].
    pub fn placement(&self) -> &PopupRequest {
        &self.placement
    }

    /// What the popup is a popup of.
    pub fn parent(&self) -> Parent {
        self.parent
    }

    /// The transparent margin the card is drawn inside, on each side (the backend's
    /// [`gutter`](PopupBackend::gutter)). The surface is the card's size plus twice this, and
    /// is placed this far above and left of the anchor-relative position of the card.
    pub fn gutter(&self) -> f32 {
        self.gutter
    }

    /// Tells the opener what became of the popup: [`PopupEvent::Ready`] once its surface is up,
    /// [`PopupEvent::Refused`] if the host will not make it, [`PopupEvent::Dismissed`] when the
    /// host takes it away (an outside click, Escape on the grab). The panel answers `Dismissed`
    /// by closing the menu; the host then gets a [`PopupBackend::close`]. Call it on the thread
    /// that runs the roots, outside a render.
    pub fn notify(&self, event: PopupEvent) {
        (self.on_event)(event);
    }

    /// The `notify` callback, for a host that keeps it beyond the request.
    pub fn notifier(&self) -> Rc<dyn Fn(PopupEvent)> {
        self.on_event.clone()
    }
}

/// How a host with surfaces of its own opens the popups of a tree: menus, submenus, dropdown
/// lists, popovers.
///
/// A [`Panel`](crate::shell::panel::Panel) that would draw a popup inside its own surface asks
/// the backend installed for its root instead ([`EmbedRoot::set_popup_backend`](
/// crate::embed::EmbedRoot::set_popup_backend)). The backend makes a surface placed against the
/// anchor, draws the card in it with [`EmbedRoot::popup`](crate::embed::EmbedRoot::popup) (a
/// second root that shares the opener's reactive state), and tells the opener what happens to it
/// through [`OpenRequest::notify`]. The opener keeps the keyboard: the host sends the keys it gets
/// for a popup to the root the popup grew from.
///
/// All methods run on the thread that runs the roots.
pub trait PopupBackend {
    /// Whether popups can be opened now. A backend that says no leaves the popup in its opener.
    fn available(&self) -> bool;
    /// Logical pixels of transparent surface the host gives the card on each side, for a shadow
    /// drawn in the buffer. The card is drawn this far in from the popup root's corner: a host
    /// that draws shadows as node effects returns 0 and makes tight buffers.
    fn gutter(&self) -> f32 {
        0.0
    }
    /// Starts opening a popup and returns its token. Call [`OpenRequest::notify`] with `Ready`
    /// or `Refused` once. The backend is called from a component's render or handler: it must
    /// not block, and must not touch the opener's root from inside this call.
    fn open(&self, request: OpenRequest) -> Token;
    /// Gives the popup's card a new size (logical pixels, without the gutter).
    fn resize(&self, token: Token, size: (f32, f32));
    /// Closes the popup and every popup opened from it, the newest first.
    fn close(&self, token: Token);
}

/// Records a popup in the window stack, above its parent.
pub(super) fn register(token: Token, parent: Parent) {
    crate::layers::with_stack(|stack| {
        let parent_id = match parent {
            Parent::Window(id) => {
                if !stack.contains(id) {
                    stack.open(
                        id,
                        crate::layers::WindowKind::Toplevel,
                        None,
                        false,
                        "window",
                    );
                }
                id
            }
            Parent::Popup(parent) => stack_id(parent),
        };
        stack.open(
            stack_id(token),
            crate::layers::WindowKind::Popup,
            Some(parent_id),
            false,
            "popup",
        );
    });
}

fn unregister(token: Token) {
    crate::layers::with_stack(|stack| stack.close(stack_id(token)));
}

/// A popup's id in the window stack: popups are not winit windows until they open, so they are
/// numbered apart from them.
pub(super) fn stack_id(token: Token) -> u64 {
    (1 << 62) | token
}

/// What a [`FakeBackend`] was asked, in order.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Call {
    Open {
        token: Token,
        placement: PopupRequest,
        parent: Parent,
    },
    Resize {
        token: Token,
        size: (f32, f32),
    },
    Close {
        token: Token,
    },
}

/// A backend with no windows: it records what it is asked and answers `Ready` at once, or
/// `Refused` when told to. A test plays the compositor with [`dismiss`](Self::dismiss).
#[derive(Default)]
pub(crate) struct FakeBackend {
    calls: RefCell<Vec<Call>>,
    handlers: RefCell<HashMap<Token, Rc<dyn Fn(PopupEvent)>>>,
    parents: RefCell<HashMap<Token, Parent>>,
    next: Cell<Token>,
    refuse: Cell<bool>,
    unavailable: Cell<bool>,
}

impl FakeBackend {
    pub(crate) fn calls(&self) -> Vec<Call> {
        self.calls.borrow().clone()
    }

    pub(crate) fn clear_calls(&self) {
        self.calls.borrow_mut().clear();
    }

    /// The next popups are refused.
    pub(crate) fn refuse_next(&self, refuse: bool) {
        self.refuse.set(refuse);
    }

    pub(crate) fn set_unavailable(&self, unavailable: bool) {
        self.unavailable.set(unavailable);
    }

    /// The compositor dismisses `token`, as it does on a press elsewhere.
    pub(crate) fn dismiss(&self, token: Token) {
        let handler = self.handlers.borrow().get(&token).cloned();
        if let Some(handler) = handler {
            handler(PopupEvent::Dismissed);
        }
    }

    /// The tokens that are open (opened and not closed), oldest first.
    pub(crate) fn open_tokens(&self) -> Vec<Token> {
        let mut tokens: Vec<Token> = self.handlers.borrow().keys().copied().collect();
        tokens.sort_unstable();
        tokens
    }
}

impl PopupBackend for FakeBackend {
    fn available(&self) -> bool {
        !self.unavailable.get()
    }

    fn gutter(&self) -> f32 {
        MARGIN
    }

    fn open(&self, request: OpenRequest) -> Token {
        let token = self.next.get() + 1;
        self.next.set(token);
        self.calls.borrow_mut().push(Call::Open {
            token,
            placement: request.placement,
            parent: request.parent,
        });
        self.parents.borrow_mut().insert(token, request.parent);
        if !self.refuse.get() {
            register(token, request.parent);
        }
        if self.refuse.get() {
            (request.on_event)(PopupEvent::Refused);
        } else {
            self.handlers
                .borrow_mut()
                .insert(token, request.on_event.clone());
            (request.on_event)(PopupEvent::Ready);
        }
        token
    }

    fn resize(&self, token: Token, size: (f32, f32)) {
        self.calls.borrow_mut().push(Call::Resize { token, size });
    }

    fn close(&self, token: Token) {
        // Newest first, the children of `token` before it.
        let mut doomed = vec![token];
        let mut index = 0;
        while index < doomed.len() {
            let parent = doomed[index];
            let mut children: Vec<Token> = self
                .parents
                .borrow()
                .iter()
                .filter(|(child, kind)| {
                    **kind == Parent::Popup(parent) && self.handlers.borrow().contains_key(*child)
                })
                .map(|(child, _)| *child)
                .collect();
            children.sort_unstable();
            doomed.extend(children);
            index += 1;
        }
        doomed.reverse();
        for token in doomed {
            if self.handlers.borrow_mut().remove(&token).is_some() {
                self.calls.borrow_mut().push(Call::Close { token });
                unregister(token);
            }
        }
    }
}
