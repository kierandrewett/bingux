//! The pictures of file rows: a file's thumbnail from the desktop's cache, made by the desktop's thumbnailer when the cache has
//! none, while the row shows the file type's icon until the picture arrives.
//!
//! The file is looked at off the card's thread: a lookup reads the cache, a missing picture is made by running a thumbnailer
//! program (at most [`WORKERS`] at a time, each stopped after five seconds, [`MAX_PENDING`] files waiting at most). A file no
//! program can read keeps its icon, and its failure is recorded in the cache, so the next card does not ask again.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use bingux_files::thumbnailer::{TIMEOUT, Thumbnailers};
use bingux_shell_host::{LateWaker, Worker};

/// Thumbnailers that run at once.
pub const WORKERS: usize = 2;
/// Files that may wait for a picture at once; the rest are asked for again with the next list.
pub const MAX_PENDING: usize = 40;
/// Settled files kept in mind; a longer list starts over.
const KEEP: usize = 400;

/// Finds or makes the picture of a file: `None` when it has none.
pub type Resolver = Arc<dyn Fn(&Path) -> Option<PathBuf> + Send + Sync>;

/// The resolver of the desktop: the cache, then the installed thumbnailers.
pub fn desktop() -> Resolver {
    let thumbnailers = Thumbnailers::load();
    Arc::new(move |path| thumbnailers.picture(path, TIMEOUT))
}

#[derive(Default)]
struct State {
    queue: VecDeque<PathBuf>,
    /// Files asked for and not yet taken by the card: waiting, being made, or settled and not taken. A file leaves this set
    /// in [`Thumbs::take`], when it enters `known`, so a request between the two never asks for it again.
    pending: HashSet<PathBuf>,
    settled: Vec<(PathBuf, Option<PathBuf>)>,
    stopped: bool,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The picture finder: its threads and what they have settled.
pub struct Thumbs {
    shared: Arc<Shared>,
    /// The threads, told to stop when the finder is dropped, which is when the plugin's generation retires. A thumbnailer
    /// that is still running ends alone after the drop (its own timeout is [`TIMEOUT`]).
    _threads: Vec<Worker>,
    /// What the threads settled and the card has taken: the picture of a file, or `None` for a file that has none.
    known: HashMap<PathBuf, Option<PathBuf>>,
}

impl Thumbs {
    /// The threads, waking the shell through `waker` whenever a picture arrives.
    pub fn start(waker: LateWaker, resolver: Resolver) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(State::default()),
            wake: Condvar::new(),
        });
        let threads = (0..WORKERS)
            .filter_map(|number| {
                let work_shared = Arc::clone(&shared);
                let wake_shared = Arc::clone(&shared);
                let waker = waker.clone();
                let resolver = Arc::clone(&resolver);
                Worker::spawn(
                    &format!("search-thumbs-{number}"),
                    move || {
                        wake_shared.lock().stopped = true;
                        wake_shared.wake.notify_all();
                    },
                    move |_| work(&work_shared, &waker, &resolver),
                )
                .ok()
            })
            .collect();
        Self {
            shared,
            _threads: threads,
            known: HashMap::new(),
        }
    }

    /// Asks for the picture of the file at `path` unless it is known or on its way.
    pub fn request(&mut self, path: &str) {
        let path = PathBuf::from(path);
        if !path.is_absolute() || self.known.contains_key(&path) {
            return;
        }
        let mut state = self.shared.lock();
        if state.pending.len() >= MAX_PENDING || !state.pending.insert(path.clone()) {
            return;
        }
        state.queue.push_back(path);
        drop(state);
        self.shared.wake.notify_one();
    }

    /// Takes what the threads settled; whether any picture changed.
    pub fn take(&mut self) -> bool {
        let settled = {
            let mut state = self.shared.lock();
            let settled = std::mem::take(&mut state.settled);
            for (path, _) in &settled {
                state.pending.remove(path);
            }
            settled
        };
        if self.known.len() + settled.len() > KEEP {
            self.known.clear();
        }
        let mut changed = false;
        for (path, picture) in settled {
            changed |= picture.is_some();
            self.known.insert(path, picture);
        }
        changed
    }

    /// The picture of the file at `path`, once it is known.
    pub fn picture(&self, path: &str) -> Option<PathBuf> {
        self.known.get(Path::new(path)).cloned().flatten()
    }

    /// Files asked for whose result the card has not taken yet.
    pub fn pending(&self) -> usize {
        self.shared.lock().pending.len()
    }
}

fn work(shared: &Shared, waker: &LateWaker, resolver: &Resolver) {
    loop {
        let path = {
            let mut state = shared.lock();
            loop {
                if state.stopped {
                    return;
                }
                if let Some(path) = state.queue.pop_front() {
                    break path;
                }
                state = shared
                    .wake
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        };
        // A panic in a thumbnailer's parser must not take the thread, and with it every later picture, away.
        let picture = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| resolver(&path)))
            .ok()
            .flatten();
        let mut state = shared.lock();
        state.settled.push((path, picture));
        drop(state);
        waker.wake();
    }
}

#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    fn until(thumbs: &mut Thumbs, mut done: impl FnMut(&Thumbs) -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            thumbs.take();
            if done(thumbs) {
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("the pictures did not arrive");
    }

    #[test]
    fn a_requested_picture_arrives_and_a_file_without_one_is_settled_too() {
        let resolver: Resolver = Arc::new(|path| {
            (path == Path::new("/a/with.png")).then(|| PathBuf::from("/cache/with.png"))
        });
        let mut thumbs = Thumbs::start(LateWaker::new(), resolver);
        thumbs.request("/a/with.png");
        thumbs.request("/a/without.txt");
        assert_eq!(thumbs.picture("/a/with.png"), None, "not before it is made");
        until(&mut thumbs, |thumbs| thumbs.pending() == 0);
        thumbs.take();
        assert_eq!(
            thumbs.picture("/a/with.png"),
            Some(PathBuf::from("/cache/with.png"))
        );
        assert_eq!(thumbs.picture("/a/without.txt"), None);
    }

    #[test]
    fn a_file_is_asked_for_once_and_a_relative_path_never() {
        let asked = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&asked);
        let resolver: Resolver = Arc::new(move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
            None
        });
        let mut thumbs = Thumbs::start(LateWaker::new(), resolver);
        for _ in 0..3 {
            thumbs.request("/a/once.png");
        }
        thumbs.request("relative.png");
        until(&mut thumbs, |thumbs| thumbs.pending() == 0);
        thumbs.take();
        thumbs.request("/a/once.png");
        assert_eq!(thumbs.pending(), 0, "a settled file is not asked for again");
        assert_eq!(asked.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn at_most_two_run_at_once_and_forty_wait() {
        let (running, peak) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (inside, highest) = (Arc::clone(&running), Arc::clone(&peak));
        let resolver: Resolver = Arc::new(move |_| {
            let now = inside.fetch_add(1, Ordering::SeqCst) + 1;
            highest.fetch_max(now, Ordering::SeqCst);
            thread::sleep(Duration::from_millis(5));
            inside.fetch_sub(1, Ordering::SeqCst);
            None
        });
        let mut thumbs = Thumbs::start(LateWaker::new(), resolver);
        for number in 0..60 {
            thumbs.request(&format!("/a/{number}.png"));
        }
        assert!(
            thumbs.pending() <= MAX_PENDING,
            "the rest are left for the next list"
        );
        until(&mut thumbs, |thumbs| thumbs.pending() == 0);
        assert!(peak.load(Ordering::SeqCst) <= WORKERS);
        thumbs.take();
        for number in 0..60 {
            thumbs.request(&format!("/a/{number}.png"));
        }
        until(&mut thumbs, |thumbs| thumbs.pending() == 0);
    }

    #[test]
    fn a_resolver_that_panics_costs_one_picture_not_the_thread() {
        let resolver: Resolver = Arc::new(|path| {
            assert_ne!(
                path,
                Path::new("/a/bad.png"),
                "a thumbnailer's parser failed"
            );
            Some(path.to_path_buf())
        });
        let mut thumbs = Thumbs::start(LateWaker::new(), resolver);
        thumbs.request("/a/bad.png");
        until(&mut thumbs, |thumbs| thumbs.pending() == 0);
        for name in ["/a/1.png", "/a/2.png", "/a/3.png"] {
            thumbs.request(name);
        }
        until(&mut thumbs, |thumbs| {
            thumbs.picture("/a/1.png").is_some()
                && thumbs.picture("/a/2.png").is_some()
                && thumbs.picture("/a/3.png").is_some()
        });
        assert_eq!(thumbs.picture("/a/bad.png"), None);
    }
}
