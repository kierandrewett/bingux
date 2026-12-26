//! Notices that a configuration file changed, off the caller's thread.
//!
//! The QML shell re-read `bingux.toml` and `top-bar.ini` when they changed (`BinguxPreferences.qml:259-266`). A plugin has no file
//! watching of its own and must not read files on its plugin thread, so a [`Watch`] looks at each file's modification time and
//! size on a thread of its own and calls `changed` there when either moved. `changed` runs on the watch thread: it reads and
//! parses what it needs there and queues the result (a send that wakes the plugin's loop), and the plugin thread only applies it.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

/// What a file looked like at one look: absent, or its modification time and size.
type Stamp = Option<(SystemTime, u64)>;

fn stamp(path: &PathBuf) -> Stamp {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// A running look at some files. Dropping it ends the thread within one interval.
pub struct Watch {
    stop: Arc<AtomicBool>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Looks at `paths` every `interval` and calls `changed` once for each look at which any of them differs from the look before
/// (a file that appeared, went or was written counts). The baseline is taken here, before the thread starts, so a write made
/// after the caller read the files and before the first look still counts as a change and is not lost.
///
/// # Errors
///
/// The thread could not be started: nothing is watched.
pub fn watch(
    paths: Vec<PathBuf>,
    interval: Duration,
    changed: impl Fn() + Send + 'static,
) -> std::io::Result<Watch> {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let mut last: Vec<Stamp> = paths.iter().map(stamp).collect();
    std::thread::Builder::new()
        .name("config-watch".to_owned())
        .spawn(move || {
            while !flag.load(Ordering::Relaxed) {
                std::thread::sleep(interval);
                if flag.load(Ordering::Relaxed) {
                    break;
                }
                let now: Vec<Stamp> = paths.iter().map(stamp).collect();
                if now != last {
                    last = now;
                    changed();
                }
            }
        })?;
    Ok(Watch { stop })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn a_write_a_new_file_and_a_removed_file_are_each_noticed_and_a_quiet_file_is_not() {
        let dir = tempfile::tempdir().expect("a directory");
        let file = dir.path().join("a.toml");
        let (sender, receiver) = mpsc::channel();
        let _watch = watch(vec![file.clone()], Duration::from_millis(20), move || {
            let _ = sender.send(());
        })
        .expect("the watch starts");
        assert!(
            receiver.recv_timeout(Duration::from_millis(200)).is_err(),
            "nothing changed"
        );
        std::fs::write(&file, "one").expect("written");
        receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("the new file is noticed");
        std::fs::write(&file, "longer text").expect("written");
        receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("the write is noticed");
        std::fs::remove_file(&file).expect("removed");
        receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("the removal is noticed");
    }

    #[test]
    fn dropping_the_watch_ends_it() {
        let dir = tempfile::tempdir().expect("a directory");
        let file = dir.path().join("a.toml");
        let (sender, receiver) = mpsc::channel();
        let watching = watch(vec![file.clone()], Duration::from_millis(20), move || {
            let _ = sender.send(());
        })
        .expect("the watch starts");
        drop(watching);
        std::thread::sleep(Duration::from_millis(100));
        std::fs::write(&file, "late").expect("written");
        // The thread ended and dropped its sender, so the channel is closed; a live thread would leave it open (a timeout).
        assert_eq!(
            receiver.recv_timeout(Duration::from_millis(300)),
            Err(mpsc::RecvTimeoutError::Disconnected),
            "the thread ended and noticed nothing"
        );
    }

    #[test]
    fn a_write_between_the_callers_read_and_the_first_look_is_noticed() {
        let dir = tempfile::tempdir().expect("a directory");
        let file = dir.path().join("a.toml");
        std::fs::write(&file, "x").expect("written");
        let (sender, receiver) = mpsc::channel();
        // A slow first interval: the write below lands before the thread's first look.
        let _watch = watch(vec![file.clone()], Duration::from_millis(300), move || {
            let _ = sender.send(());
        })
        .expect("the watch starts");
        std::fs::write(&file, "a longer text").expect("written");
        receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("the early write is noticed");
    }
}
