//! Notices that a configuration file changed, off the caller's thread.
//!
//! The QML shell re-read `bingux.toml` and `top-bar.ini` when they changed (`BinguxPreferences.qml:259-266`). A plugin has no file
//! watching of its own and must not read files on its plugin thread, so a [`Watch`] looks at each file's modification time and
//! size on a thread of its own and calls `changed` there when either moved. `changed` only passes the news on (a queue send that
//! wakes the plugin's loop); the plugin reads the file on its own thread.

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
/// (a file that appeared, went or was written counts). The first look is the baseline and calls nothing.
pub fn watch(
    paths: Vec<PathBuf>,
    interval: Duration,
    changed: impl Fn() + Send + 'static,
) -> Watch {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let spawned = std::thread::Builder::new()
        .name("config-watch".to_owned())
        .spawn(move || {
            let mut last: Vec<Stamp> = paths.iter().map(stamp).collect();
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
        });
    // No thread: nothing is watched and the plugin keeps what it read at start.
    drop(spawned);
    Watch { stop }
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
        });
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
        });
        drop(watching);
        std::thread::sleep(Duration::from_millis(100));
        std::fs::write(&file, "late").expect("written");
        assert!(receiver.recv_timeout(Duration::from_millis(300)).is_err());
    }
}
