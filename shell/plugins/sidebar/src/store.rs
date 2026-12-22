//! Writing the files off the plugin's thread.
//!
//! A write is a small file made whole beside its place and moved over it ([`crate::ini::Ini::save`]), but it still waits for the
//! disk, and the compositor's plugin thread never does that (`design/shell.md`, "Native plugins"). A [`Store`] holds one worker;
//! a write is a message to it. The worker keeps only the newest text for a file it has not written yet, and writes what is left
//! before it ends with the plugin's generation, so a note typed a moment before the sidebar was reloaded is not lost.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, PoisonError};

use bingux_shell_host::Worker;

use crate::ini::Ini;

/// What the worker is told.
enum Job {
    /// Write `ini` to `path`.
    Write(PathBuf, Ini),
    /// Set a preference of `bingux.toml`.
    Preference(&'static str, String),
}

/// The writer.
pub struct Store {
    sender: Arc<Mutex<Option<Sender<Job>>>>,
    _worker: Worker,
}

impl Store {
    /// Starts the worker.
    ///
    /// # Errors
    ///
    /// The thread could not be started.
    pub fn start() -> std::io::Result<Self> {
        let (sender, receiver) = mpsc::channel::<Job>();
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
                    for job in std::iter::once(first).chain(receiver.try_iter()) {
                        match job {
                            Job::Write(path, ini) => {
                                files.insert(path, ini);
                            }
                            Job::Preference(key, value) => preferences.push((key, value)),
                        }
                    }
                    for (path, ini) in files {
                        let _ = ini.save(&path);
                    }
                    for (key, value) in preferences {
                        let _ = bingux_config::set_value(key, serde_json::Value::String(value));
                    }
                }
            },
        )?;
        Ok(Self {
            sender,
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
            let _ = sender.send(job);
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_is_made_by_the_time_the_store_ends() {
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
        assert_eq!(Ini::load(&path).get("note"), Some("three"));
    }
}
