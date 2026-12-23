//! Writing the files off the plugin's thread.
//!
//! A write is a small file made whole beside its place and moved over it ([`crate::ini::Ini::save`]), but it still waits for the
//! disk, and the compositor's plugin thread never does that (`design/shell.md`, "Native plugins"). A [`Store`] holds one worker;
//! a write is a message to it. The worker keeps only the newest text for a file it has not written yet, and writes what is left
//! after it is told to stop with the plugin's generation (dropping the [`Store`] does not wait for it), so a note typed a moment
//! before the sidebar was reloaded is written by the old generation's thread while the new one runs.
//!
//! When the session ends the process goes as soon as the plugin thread has returned, and the worker with it. Each message is counted
//! from the moment it is queued until its file is made ([`Pending`]), and the plugin's shutdown hook waits for none to be left
//! ([`Store::finish_within`]): a note typed just before logout is in its file when the process ends. Nothing waits in normal use.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bingux_shell_host::{Pending, Started, Worker};

use crate::ini::Ini;

/// What the worker is told.
enum Job {
    /// Write `ini` to `path`.
    Write(PathBuf, Ini),
    /// Set a preference of `bingux.toml`.
    Preference(&'static str, String),
}

/// A job, and the count that keeps the shutdown waiting for it until its file is made.
type Queued = (Job, Started);

/// The writer.
pub struct Store {
    sender: Arc<Mutex<Option<Sender<Queued>>>>,
    pending: Pending,
    _worker: Worker,
}

impl Store {
    /// Starts the worker.
    ///
    /// # Errors
    ///
    /// The thread could not be started.
    pub fn start() -> std::io::Result<Self> {
        Self::start_saving(|path, ini| {
            let _ = ini.save(path);
        })
    }

    /// [`start`](Self::start) with the function that makes a file, so that a test can hand it one that is slow.
    fn start_saving(save: impl Fn(&Path, &Ini) + Send + 'static) -> std::io::Result<Self> {
        let (sender, receiver) = mpsc::channel::<Queued>();
        let sender = Arc::new(Mutex::new(Some(sender)));
        let closer = Arc::clone(&sender);
        let worker = Worker::spawn(
            "sidebar-store",
            // Dropping the sender ends the worker's wait for a job once the queue is empty.
            move || {
                closer.lock().unwrap_or_else(PoisonError::into_inner).take();
            },
            move |_stop| {
                while let Ok(first) = receiver.recv() {
                    // Everything that is waiting, newest of each file last.
                    let mut files: BTreeMap<PathBuf, Ini> = BTreeMap::new();
                    let mut preferences: Vec<(&'static str, String)> = Vec::new();
                    let mut queued: Vec<Started> = Vec::new();
                    for (job, started) in std::iter::once(first).chain(receiver.try_iter()) {
                        queued.push(started);
                        match job {
                            Job::Write(path, ini) => {
                                files.insert(path, ini);
                            }
                            Job::Preference(key, value) => preferences.push((key, value)),
                        }
                    }
                    for (path, ini) in files {
                        save(&path, &ini);
                    }
                    for (key, value) in preferences {
                        let _ = bingux_config::set_value(key, serde_json::Value::String(value));
                    }
                    // Made: a shutdown that waits for the writes may go on.
                    drop(queued);
                }
            },
        )?;
        Ok(Self {
            sender,
            pending: Pending::default(),
            _worker: worker,
        })
    }

    fn send(&self, job: Job) {
        if let Some(sender) = self
            .sender
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            let _ = sender.send((job, self.pending.begin()));
        }
    }

    /// Writes `ini` to `path` soon.
    pub fn write(&self, path: PathBuf, ini: Ini) {
        self.send(Job::Write(path, ini));
    }

    /// Sets the text preference `key` (`desktop.sidebar_edge`) of `bingux.toml`.
    pub fn preference(&self, key: &'static str, value: &str) {
        self.send(Job::Preference(key, value.to_owned()));
    }

    /// Waits up to `within` until every write queued so far is made; answers whether it is. For the plugin's shutdown hook, which
    /// the session's end runs on the plugin thread just before the process goes: it returns at once when nothing is queued, and
    /// no other call waits.
    pub fn finish_within(&self, within: Duration) -> bool {
        self.pending.finished_within(within)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The test that follows runs this binary again, with `CHILD` naming what to do; in a normal run this is a test that does nothing.
    const CHILD: &str = "BINGUX_SIDEBAR_STORE_TEST_CHILD";

    /// The text a note holds in the tests that end the process.
    const TYPED: &str = "typed just before the session ended";

    /// How long the child's disk takes to make a file: longer than it takes the process to end, which is what loses the write.
    const SLOW_DISK: Duration = Duration::from_millis(1500);

    #[test]
    fn what_is_waiting_is_written_after_the_store_is_dropped() {
        let directory = tempfile::tempdir().expect("a directory");
        let path = directory.path().join("note.ini");
        {
            let store = Store::start().expect("a worker");
            for text in ["one", "two", "three"] {
                let mut ini = Ini::default();
                ini.set("note", text);
                store.write(path.clone(), ini);
            }
        }
        // The drop does not wait for the thread; it finishes the queue by itself.
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while Ini::load(&path).get("note") != Some("three") {
            assert!(
                std::time::Instant::now() < until,
                "the last note was never written"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// The shutdown hook waits for the queue, and not for the bound: the file is there when it returns, on a disk that takes a while.
    #[test]
    fn finishing_returns_when_what_was_queued_is_written() {
        let directory = tempfile::tempdir().expect("a directory");
        let path = directory.path().join("note.ini");
        let store = Store::start_saving(|path, ini| {
            std::thread::sleep(Duration::from_millis(150));
            let _ = ini.save(path);
        })
        .expect("a worker");
        assert!(
            store.finish_within(Duration::from_secs(30)),
            "with nothing queued there is nothing to wait for"
        );
        let mut ini = Ini::default();
        ini.set("note", "kept");
        store.write(path.clone(), ini);
        assert!(!path.exists(), "the disk is slow: the file is not made yet");
        assert!(
            store.finish_within(Duration::from_secs(30)),
            "the write was made within the bound"
        );
        assert_eq!(Ini::load(&path).get("note"), Some("kept"));
    }

    #[test]
    fn finishing_gives_up_when_the_bound_is_over() {
        let directory = tempfile::tempdir().expect("a directory");
        let store = Store::start_saving(|_, _| std::thread::sleep(Duration::from_millis(600)))
            .expect("a worker");
        store.write(directory.path().join("note.ini"), Ini::default());
        assert!(
            !store.finish_within(Duration::from_millis(30)),
            "a write still going when the bound is over is not waited for"
        );
    }

    /// The child of [`a_note_written_just_before_the_process_ends_is_kept_only_when_the_hook_waits_for_it`]: queues the write of a note
    /// on a slow disk, optionally waits for it as the shutdown hook does, and ends the process at once, as the compositor does when
    /// the plugin thread returns. It does nothing in a normal run.
    #[test]
    fn child_that_ends_the_process_after_a_write() {
        let Ok(spec) = std::env::var(CHILD) else {
            return;
        };
        let (path, hook) = spec.split_once('|').expect("a path and what the hook does");
        let store = Store::start_saving(|path, ini| {
            std::thread::sleep(SLOW_DISK);
            let _ = ini.save(path);
        })
        .expect("a worker");
        let mut ini = Ini::default();
        ini.set("note", TYPED);
        store.write(PathBuf::from(path), ini);
        if hook == "waits" {
            assert!(
                store.finish_within(Duration::from_secs(30)),
                "the write was made"
            );
        }
        // Not a return from `main`: nothing waits for the worker, as nothing does when the compositor's process ends.
        std::process::exit(0);
    }

    /// A note typed and then the end of the session: the write is queued on a thread that dies with the process. Without the wait
    /// the file is never made (the control, which is what the plugin did before its hook waited); with it, the file holds the note.
    #[test]
    fn a_note_written_just_before_the_process_ends_is_kept_only_when_the_hook_waits_for_it() {
        let directory = tempfile::tempdir().expect("a directory");
        let run = |hook: &str| {
            let path = directory.path().join(format!("note-{hook}.ini"));
            let status =
                std::process::Command::new(std::env::current_exe().expect("this test binary"))
                    .args([
                        "--exact",
                        "store::tests::child_that_ends_the_process_after_a_write",
                        "--test-threads=1",
                    ])
                    .env(CHILD, format!("{}|{hook}", path.display()))
                    .output()
                    .expect("the child runs");
            assert!(
                status.status.success(),
                "the child failed: {}",
                String::from_utf8_lossy(&status.stdout)
            );
            path
        };
        let lost = run("returns");
        assert!(
            !lost.exists(),
            "the process ended before the disk made the file, which the control relies on"
        );
        let kept = run("waits");
        assert_eq!(Ini::load(&kept).get("note"), Some(TYPED));
    }
}
