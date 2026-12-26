//! The metrics feed on the plugin's thread: the worker of `bingux-statusd-client` on a thread of its own, and its queue.
//!
//! The worker reads `metrics-v1.sock` and checks every record (`bingux_statusd_client::feed`). The plugin thread drains the
//! queue, checks nothing again, and keeps the last five minutes of samples (`Desk::drain`).

use std::path::PathBuf;
use std::sync::mpsc::Receiver;

use bingux_shell_host::LateWaker;
use bingux_statusd_client::feed::{self, Message};
use bingux_statusd_client::record::Detail;

use crate::wire;

/// The worker's queue.
pub struct Feed {
    receiver: Receiver<Message>,
}

impl Feed {
    pub fn drain(&self) -> Vec<Message> {
        self.receiver.try_iter().collect()
    }
}

/// Starts the worker; it ends when the [`Feed`] is dropped.
pub fn start(path: Option<PathBuf>, wake: &LateWaker) -> Feed {
    let (sender, receiver) = wire::channel(wake);
    if let Some(path) = path {
        let _ = std::thread::Builder::new()
            .name("panes-metrics".to_owned())
            .spawn(move || {
                feed::run(&path, Detail::Everything, |message| {
                    sender.send(message).is_ok()
                })
            });
    }
    Feed { receiver }
}
