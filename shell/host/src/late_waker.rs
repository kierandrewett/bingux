//! A [`Waker`] for threads that start before the shell exists (a plugin's workers are started while it sets itself up).

use std::sync::{Arc, OnceLock};

use crate::shell::Waker;

/// It does nothing until [`Shell::bind`](crate::Shell::bind) ties it to a shell, so whatever a worker made before that is read
/// by the plugin's first turn instead.
#[derive(Clone, Default)]
pub struct LateWaker(Arc<OnceLock<Waker>>);

impl LateWaker {
    /// A waker that is not bound yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Asks the shell it is bound to for a turn. Cheap, and safe from any thread.
    pub fn wake(&self) {
        if let Some(waker) = self.0.get() {
            waker.wake();
        }
    }

    pub(crate) fn bind(&self, waker: Waker) {
        let _ = self.0.set(waker);
    }
}
