//! Covers a player names by address (`mpris:artUrl` of `https://…`), as `AlbumArtwork.qml` shows them: the QML's `Image` fetches
//! the address and `AlbumArtCache.qml` keeps the last twelve decoded. Here each address is fetched once, on a thread of its own
//! (`ureq`, as the workspace's other crates fetch), into a file of the user's cache, and the card draws the file.
//! The cache keeps the twelve addresses asked for last ([`CAPACITY`]); the files of the others are deleted.

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use std::{cell::RefCell, fs};

use bingux_shell_host::Worker;

/// How many covers are kept (`AlbumArtCache.capacity`).
pub const CAPACITY: usize = 12;
/// The biggest cover fetched, in bytes.
const MAX_BYTES: u64 = 16 << 20;
/// How long a fetch may take.
const TIMEOUT: Duration = Duration::from_secs(20);

/// The covers fetched so far.
pub struct Covers {
    dir: PathBuf,
    /// The addresses whose fetch is running or has failed; a cover that is on disk is not in it.
    asked: Arc<Mutex<HashSet<String>>>,
    /// The addresses in the order they were asked for, the oldest first.
    order: RefCell<Vec<String>>,
    workers: RefCell<Vec<Worker>>,
}

/// The file an address is kept in: its FNV-1a hash.
fn file_name(url: &str) -> String {
    let hash = url.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{hash:016x}.cover")
}

/// Whether `url` is one this fetches.
pub fn is_remote(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

fn cache_dir() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .unwrap_or_else(|| PathBuf::from(".cache"))
        .join("bingux/covers")
}

fn download(url: &str, to: &Path) -> bool {
    let part = to.with_extension("part");
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .build()
        .into();
    let fetched = agent
        .get(url)
        .call()
        .ok()
        .and_then(|mut response| {
            let mut bytes = Vec::new();
            response
                .body_mut()
                .as_reader()
                .take(MAX_BYTES + 1)
                .read_to_end(&mut bytes)
                .ok()?;
            (bytes.len() as u64 <= MAX_BYTES).then_some(bytes)
        })
        .is_some_and(|bytes| fs::write(&part, bytes).is_ok());
    if fetched && fs::rename(&part, to).is_ok() {
        true
    } else {
        let _ = fs::remove_file(&part);
        false
    }
}

impl Covers {
    /// Covers kept in the user's cache directory.
    pub fn new() -> Self {
        Self::in_dir(cache_dir())
    }

    pub fn in_dir(dir: PathBuf) -> Self {
        Self {
            dir,
            asked: Arc::default(),
            order: RefCell::default(),
            workers: RefCell::default(),
        }
    }

    /// The file of the cover at `url`, once it is there. The first ask starts the fetch and answers `None`; a later one finds the file. An address that failed answers `None` for good, as the QML's `Image` stays in its error state.
    pub fn file(&self, url: &str) -> Option<PathBuf> {
        if !is_remote(url) {
            return None;
        }
        self.retain(url);
        let path = self.dir.join(file_name(url));
        if path.is_file() {
            return Some(path);
        }
        if !self.asked.lock().ok()?.insert(url.to_owned()) {
            return None;
        }
        self.workers
            .borrow_mut()
            .retain(|worker| !worker.is_finished());
        let (dir, address, to) = (self.dir.clone(), url.to_owned(), path);
        let shared = Arc::clone(&self.asked);
        let started = Worker::spawn(
            "sidebar-cover",
            || {},
            move |_| {
                let _ = fs::create_dir_all(&dir);
                // A fetch that failed stays asked, so it is not tried again; one that worked leaves its file.
                if download(&address, &to)
                    && let Ok(mut asked) = shared.lock()
                {
                    asked.remove(&address);
                }
            },
        );
        if let Ok(worker) = started {
            self.workers.borrow_mut().push(worker);
        }
        None
    }

    /// Notes `url` as the newest ask and deletes what the twelve before it push out.
    fn retain(&self, url: &str) {
        let mut order = self.order.borrow_mut();
        if order.last().is_some_and(|last| last == url) {
            return;
        }
        order.retain(|item| item != url);
        order.push(url.to_owned());
        while order.len() > CAPACITY {
            let old = order.remove(0);
            let _ = fs::remove_file(self.dir.join(file_name(&old)));
            if let Ok(mut asked) = self.asked.lock() {
                asked.remove(&old);
            }
        }
    }
}

impl Default for Covers {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_addresses_are_fetched() {
        assert!(is_remote("https://example.com/a.jpg"));
        assert!(is_remote("http://127.0.0.1:8000/a.jpg"));
        assert!(!is_remote("file:///a.jpg"));
        assert!(!is_remote(""));
        let covers = Covers::in_dir(tempfile::tempdir().unwrap().path().to_owned());
        assert_eq!(covers.file("file:///a.jpg"), None);
    }

    #[test]
    fn a_cover_on_disk_is_answered_at_once_and_the_thirteenth_pushes_the_first_out() {
        let dir = tempfile::tempdir().unwrap();
        let covers = Covers::in_dir(dir.path().to_owned());
        let url = |n: usize| format!("https://example.com/{n}.jpg");
        for n in 0..=CAPACITY {
            fs::write(dir.path().join(file_name(&url(n))), b"x").unwrap();
        }
        for n in 0..CAPACITY {
            assert_eq!(
                covers.file(&url(n)),
                Some(dir.path().join(file_name(&url(n))))
            );
        }
        assert!(dir.path().join(file_name(&url(0))).exists());
        covers.file(&url(CAPACITY));
        assert!(
            !dir.path().join(file_name(&url(0))).exists(),
            "the oldest cover's file is deleted"
        );
        assert!(dir.path().join(file_name(&url(CAPACITY))).exists());
    }
}
