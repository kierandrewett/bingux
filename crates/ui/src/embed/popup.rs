//! The popup side of the embed host: the root of a popup's surface, and the backend wrapper that
//! tells a root whether it has popups open.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use freya::prelude::*;

use super::{EmbedRoot, core::Core};
use crate::popup_windows::backend::{OpenRequest, Parent, PopupBackend, PopupEvent, Token};
use crate::popup_windows::{PopupOrigin, portal};

/// The root of the popup `request` asked for: its card in a surface of the card's size plus the
/// gutter on each side. It reads the contexts of the root the popup grew from.
pub(super) fn mount(request: &OpenRequest, token: Token, scale: f64) -> EmbedRoot {
    let (width, height) = request.placement.size;
    let gutter = request.gutter;
    let size = (width + 2.0 * gutter, height + 2.0 * gutter);
    let content = request.content.clone();
    let contexts = request.contexts.clone();
    let origin = PopupOrigin(request.origin);
    let root: Rc<dyn Fn() -> Element> =
        Rc::new(move || portal::popup_root(&content, &contexts, origin, token, gutter));
    EmbedRoot {
        core: Core::new(root, size, scale, |_| {}),
        tokens: None,
        open_popups: Rc::default(),
        overlay_open: Rc::default(),
    }
}

/// A host's backend, with a note of which popups of the root are open, for
/// [`EmbedRoot::wants_keyboard`]. Only popups that grow from the root itself count: the ones
/// that grow from them close with them.
pub(super) struct Tracked {
    inner: Rc<dyn PopupBackend>,
    open: Rc<RefCell<HashSet<Token>>>,
}

impl Tracked {
    pub(super) fn new(inner: Rc<dyn PopupBackend>, open: Rc<RefCell<HashSet<Token>>>) -> Self {
        Self { inner, open }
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
