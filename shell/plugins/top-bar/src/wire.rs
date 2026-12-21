//! The queues from the plugin's worker threads to its own thread. A worker that sends also wakes the plugin's loop, so the plugin
//! reads what arrived when it arrived and keeps no timer for it.

use std::sync::mpsc::{self, Receiver, SendError, Sender};

use bingux_shell_host::LateWaker;

/// The sending end of a queue to the plugin thread.
pub struct Outbox<T> {
    sender: Sender<T>,
    wake: LateWaker,
}

impl<T> Clone for Outbox<T> {
    fn clone(&self) -> Self {
        Self {
            sender: self.sender.clone(),
            wake: self.wake.clone(),
        }
    }
}

impl<T> Outbox<T> {
    /// Queues `message` and wakes the plugin's loop.
    ///
    /// # Errors
    ///
    /// The plugin dropped its end.
    pub fn send(&self, message: T) -> Result<(), SendError<T>> {
        self.sender.send(message)?;
        self.wake.wake();
        Ok(())
    }
}

/// A queue whose sends wake the shell `wake` is bound to.
pub fn channel<T>(wake: &LateWaker) -> (Outbox<T>, Receiver<T>) {
    let (sender, receiver) = mpsc::channel();
    (
        Outbox {
            sender,
            wake: wake.clone(),
        },
        receiver,
    )
}
