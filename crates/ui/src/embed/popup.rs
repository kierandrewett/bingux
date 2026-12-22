//! The popup side of the embed host: the root of a popup's surface, and the backend wrapper that
//! tells a root whether it has popups open.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use freya::prelude::*;

use super::{EmbedRoot, core::Core};
use crate::popup_windows::backend::{OpenRequest, Parent, PopupBackend, PopupEvent, Token};
use crate::popup_windows::{PopupOrigin, portal};

/// What a popup root was mounted with, to tell whether the root can show the next open of a menu.
pub(super) struct PopupMount {
    /// What the root draws now; a kept root is given the content of the menu that opens next.
    content: Rc<RefCell<crate::popup_windows::PopupContent>>,
    slot: portal::ParentSlot,
    parent: Parent,
    /// The root whose contexts the tree reads ([`OpenRequest::window`]): it is driven only while that root exists.
    pub(super) window: Option<u64>,
    origin: PopupOrigin,
    gutter: f32,
}

/// Whether the embed root `window` still exists. Its states go with it.
pub(super) fn window_alive(window: u64) -> bool {
    super::core::link_of(window).is_some()
}

/// The root of the popup `request` asked for: its card in a surface of the card's size plus the
/// gutter on each side. It reads the contexts of the root the popup grew from.
pub(super) fn mount(request: &OpenRequest, token: Token, scale: f64) -> EmbedRoot {
    let (width, height) = request.placement.size;
    let gutter = request.gutter;
    let size = (width + 2.0 * gutter, height + 2.0 * gutter);
    let content = Rc::new(RefCell::new(request.content.clone()));
    let contexts = request.contexts.clone();
    let origin = PopupOrigin(request.origin);
    let slot = portal::ParentSlot::new();
    slot.set(Some(token), (gutter, gutter));
    let window = request.window;
    let root: Rc<dyn Fn() -> Element> = {
        let (content, slot) = (content.clone(), slot.clone());
        Rc::new(move || {
            // The opener is already gone (a popup asked for in a turn that came after its root was dropped): nothing to read.
            if window.is_some_and(|window| !window_alive(window)) {
                return rect().expanded().into_element();
            }
            let current = content.borrow().clone();
            portal::popup_root_in(&current, &contexts, origin, &slot)
        })
    };
    let mut core = Core::new(root, size, scale, |_| {});
    core.read_contexts_of(window);
    EmbedRoot {
        core,
        tokens: None,
        open_popups: Rc::default(),
        overlay_open: Rc::default(),
        backend: None,
        popup: Some(PopupMount {
            content,
            slot,
            parent: request.parent,
            window,
            origin,
            gutter,
        }),
    }
}

/// Points a mounted popup root at the next open of a menu. A root can show any menu of the window it was made for, at
/// the place it was made for: the contexts it reads are that window's. False for a popup of another window or popup, or
/// at another place; the root is then left as it was.
pub(super) fn reopen(mount: &PopupMount, request: &OpenRequest, token: Token) -> bool {
    let same_window =
        matches!((mount.parent, request.parent), (Parent::Window(a), Parent::Window(b)) if a == b);
    if !same_window
        || mount.window != request.window
        || mount.window.is_some_and(|window| !window_alive(window))
        || mount.origin != PopupOrigin(request.origin)
        || mount.gutter != request.gutter
    {
        return false;
    }
    mount.slot.set(Some(token), (mount.gutter, mount.gutter));
    let previous = mount.content.replace(request.content.clone());
    request.content.take_over(&previous);
    request.content.redraw();
    true
}

/// A host's backend, with a note of which popups of the root are open, for
/// [`EmbedRoot::wants_keyboard`]. Only popups that grow from the root itself count: the ones
/// that grow from them close with them.
///
/// Every popup of the root and of the popups it opens is asked for through it, so it is where a request learns which root it
/// grew from ([`OpenRequest::window`]), and where what the opener is told of the popup stops when the opener is gone: the
/// events write the opener's state, which went with it.
pub(super) struct Tracked {
    inner: Rc<dyn PopupBackend>,
    open: Rc<RefCell<HashSet<Token>>>,
    window: u64,
}

impl Tracked {
    pub(super) fn new(
        inner: Rc<dyn PopupBackend>,
        open: Rc<RefCell<HashSet<Token>>>,
        window: u64,
    ) -> Self {
        Self {
            inner,
            open,
            window,
        }
    }

    /// Closes the popups of the root that are open, as the root is dropped.
    pub(super) fn close_all(&self) {
        let open: Vec<Token> = self.open.borrow().iter().copied().collect();
        for token in open {
            self.close(token);
        }
    }
}

impl PopupBackend for Tracked {
    fn available(&self) -> bool {
        self.inner.available()
    }

    fn gutter(&self) -> f32 {
        self.inner.gutter()
    }

    fn open(&self, mut request: OpenRequest) -> Token {
        request.window = Some(self.window);
        let window = self.window;
        let told = request.on_event.clone();
        request.on_event = Rc::new(move |event| {
            if window_alive(window) {
                told(event);
            }
        });
        let root_popup = matches!(request.parent, Parent::Window(_));
        if !root_popup {
            return self.inner.open(request);
        }
        // The token is only known once the backend has returned it, and a backend may answer
        // `Refused` before that.
        let token = Rc::new(Cell::new(None::<Token>));
        let gone = Rc::new(Cell::new(false));
        let open = self.open.clone();
        let heard = request.on_event.clone();
        {
            let (token, gone) = (token.clone(), gone.clone());
            request.on_event = Rc::new(move |event| {
                if matches!(event, PopupEvent::Dismissed | PopupEvent::Refused) {
                    gone.set(true);
                    if let Some(token) = token.get() {
                        open.borrow_mut().remove(&token);
                    }
                }
                heard(event);
            });
        }
        let opened = self.inner.open(request);
        token.set(Some(opened));
        if !gone.get() {
            self.open.borrow_mut().insert(opened);
        }
        opened
    }

    fn resize(&self, token: Token, size: (f32, f32)) {
        self.inner.resize(token, size);
    }

    fn close(&self, token: Token) {
        self.open.borrow_mut().remove(&token);
        self.inner.close(token);
    }
}
