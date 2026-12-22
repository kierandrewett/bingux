//! A [`PopupBackend`] with no windows, for tests: it records what it is asked and lets a test play the compositor.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use super::MARGIN;
use super::backend::{OpenRequest, Parent, PopupBackend, PopupEvent, Token, register, stack_id};
use super::place::PopupRequest;

fn unregister(token: Token) {
    crate::layers::with_stack(|stack| stack.close(stack_id(token)));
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

/// What a popup's opener is told when its popup's state changes.
type Handler = Rc<dyn Fn(PopupEvent)>;

/// A backend with no windows: it records what it is asked and answers `Ready` at once, or
/// `Refused` when told to. A test plays the compositor with [`dismiss`](Self::dismiss).
#[derive(Default)]
pub(crate) struct FakeBackend {
    calls: RefCell<Vec<Call>>,
    handlers: RefCell<HashMap<Token, Handler>>,
    parents: RefCell<HashMap<Token, Parent>>,
    next: Cell<Token>,
    refuse: Cell<bool>,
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
        true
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

    fn resize(&self, token: Token, placement: &PopupRequest) {
        self.calls.borrow_mut().push(Call::Resize {
            token,
            size: placement.size,
        });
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
