//! A value the host writes and a root reads: how a plugin's state reaches the tree it draws.
//!
//! An [`EmbedRoot`](super::EmbedRoot) renders from its own reactive state, which only its own
//! components can write. A shell surface also shows what its host knows (the audio level, the
//! workspace in use, a notification that arrived), which changes outside the tree. [`Shared`] is
//! the seam: the host keeps one, a clone goes into the `app` closure of the root, the closure
//! reads it with [`Shared::use_value`], and the host's next [`Shared::set`] renders the root
//! again on its next [`tick`](super::EmbedRoot::tick). A value that equals the last one
//! renders nothing.
//!
//! Like the root, it belongs to the thread that ticks the root.

use std::cell::RefCell;
use std::rc::Rc;

use freya::prelude::*;

/// A value of `T` shared between a host and the roots that read it. Cloning it gives another
/// handle on the same value.
pub struct Shared<T> {
    inner: Rc<Inner<T>>,
}

struct Inner<T> {
    value: RefCell<T>,
    /// One counter per mounted reader: bumping it renders that reader again.
    readers: RefCell<Vec<(u64, State<u64>)>>,
    next: RefCell<u64>,
}

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self {
            inner: Rc::clone(&self.inner),
        }
    }
}

impl<T: Clone + PartialEq + 'static> Shared<T> {
    /// A value starting at `value`.
    pub fn new(value: T) -> Self {
        Self {
            inner: Rc::new(Inner {
                value: RefCell::new(value),
                readers: RefCell::new(Vec::new()),
                next: RefCell::new(0),
            }),
        }
    }

    /// The value now.
    pub fn get(&self) -> T {
        self.inner.value.borrow().clone()
    }

    /// Replaces the value. Every root that reads it renders again, unless `value` equals the
    /// one it replaces. Returns whether it changed.
    pub fn set(&self, value: T) -> bool {
        if *self.inner.value.borrow() == value {
            return false;
        }
        *self.inner.value.borrow_mut() = value;
        // A reader's write can mount or unmount readers, so the list is copied out first.
        let readers: Vec<State<u64>> = self
            .inner
            .readers
            .borrow()
            .iter()
            .map(|(_, state)| *state)
            .collect();
        for mut reader in readers {
            *reader.write() += 1;
        }
        true
    }

    /// The value, read inside a component or an `app` closure: the caller renders again when
    /// [`set`](Self::set) changes it. Call it on every render, as any hook.
    pub fn use_value(&self) -> T {
        let shared = self.clone();
        let reader = use_hook(move || {
            let state = State::create(0_u64);
            let id = {
                let mut next = shared.inner.next.borrow_mut();
                *next += 1;
                *next
            };
            shared.inner.readers.borrow_mut().push((id, state));
            (id, state)
        });
        let (id, state) = reader;
        let shared = self.clone();
        use_drop(move || {
            shared
                .inner
                .readers
                .borrow_mut()
                .retain(|(reader, _)| *reader != id);
        });
        // Reading the counter is what subscribes this render to the next write.
        let _ = *state.read();
        self.get()
    }
}
