//! Log lines that never wait for the log.
//!
//! Gnoblin's console log writes each line from the thread that logs it, to the compositor's standard error (`Host::log_at` is
//! that write, a few calls down). Under the guardian that is a pipe it reads and passes on to the journal or a file, so a line
//! waits as long as the pipe is full: when the reader is slow (a loaded machine, a slow journal) the write sleeps in `pipe_write`.
//! On the plugin thread that holds every plugin, whatever they are doing. The cure for the compositor itself is its own to make
//! (a queue in front of the console, as the log file has); until then no plugin line is written from the plugin thread.
//!
//! [`Say::say`] is `log_at` for the plugin thread: the line goes into a bounded queue and a thread of the plugin writes it
//! ([`Poster::log_at`] is callable from any thread). A full queue drops the line and counts it, and the count is logged as one line
//! once the thread gets to it, so a log that has stopped is seen in the log when it starts again, and nothing waits for it. The thread
//! is started by the first line after a quiet time and ends when none has come for [`LINGER`]: a plugin that says nothing has none.
//! `Host::log_at`, `Host::log`, `Gnoblin::log` and `Gnoblin::log_at` are refused by clippy in this workspace (`clippy.toml`): a
//! plugin that needs the line in the log at once is on a thread that may wait, and has a [`Poster`] for it.
//!
//! The queue belongs to the plugin's generation: [`start`] makes it (the host's `start` does) and [`finish`] gives it a moment to
//! empty and lets it go. Code that runs with none (a test with no compositor, a line from before `start`) logs directly.
//!
//! Why [`finish`] waits: the core refuses a call of a retired generation (`Poster::log_at` included), so a line still queued when the
//! generation ends cannot be written afterwards by the detached thread, whether the compositor is exiting or the plugin reloads; the
//! host cannot tell the two apart. The wait is bounded by [`FINISH_WAIT`] and costs nothing when the queue is empty. Each generation
//! has its own queue, thread and dropped count (the state is thread-local to the plugin library), so a plugin turned off and on again
//! quickly has two threads whose lines the core's log writes whole, one line at a time, and neither count is shared or lost.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use gnoblin::{Gnoblin, Host, LogLevel};

use crate::worker::{Pending, Started};

/// How many lines wait for the log before the next is dropped. A burst of a few hundred lines (a plugin that starts) fits; a
/// log that has stopped for good fills it and costs the plugin nothing more than the count.
pub const CAPACITY: usize = 512;

/// How long [`finish`] waits for the queue to empty when the generation retires: the session ends right after the plugin thread
/// returns, and the lines of its last moments are the ones read after a failure.
pub const FINISH_WAIT: Duration = Duration::from_millis(200);

/// Where a line goes once the thread takes it: the core's log (`Poster::log_at`), or a test's recorder.
pub type Sink = Box<dyn FnMut(LogLevel, &str) + Send>;

/// One line in the queue.
struct Line {
    level: LogLevel,
    text: String,
    /// Dropped when the line has been written, for [`Pending::finished_within`].
    _written: Started,
}

/// How long the thread that writes the lines stays when the queue is empty, for the line that follows the last: a plugin's lines come
/// in bursts (a start, a slow turn), and a thread started for each would cost more than the one that waits. When the time is
/// over it ends, so a quiet plugin has no thread: the shell has thirteen plugins and each had one that slept for the life of the
/// compositor.
pub const LINGER: Duration = Duration::from_secs(2);

/// The queue and the sink, shared by the plugin's [`Log`] and the thread that writes.
struct Shared {
    state: Mutex<State>,
    /// Told when a line is queued while the thread waits, and when the [`Log`] is dropped.
    queued: Condvar,
    /// Where each line goes. Held by the thread for as long as it runs, which is what keeps two threads from writing at once.
    sink: Mutex<Sink>,
    dropped: AtomicU64,
}

struct State {
    lines: VecDeque<Line>,
    /// Whether a thread is writing or waiting for the next line.
    running: bool,
    /// Whether the [`Log`] is gone: the thread writes what is left and ends.
    closed: bool,
}

/// A queue of lines and the thread that writes them, which runs only while there are lines ([`LINGER`]).
pub struct Log {
    shared: Arc<Shared>,
    pending: Pending,
}

impl Log {
    /// A queue whose lines go to the core's log from a thread called `bingux-log`.
    ///
    /// # Errors
    ///
    /// Never, but kept so that a caller that could not start the queue says so.
    pub fn start(host: &Host) -> io::Result<Self> {
        let poster = host.poster();
        Self::start_with(Box::new(move |level, text| poster.log_at(level, text)))
    }

    /// A queue whose lines go to `sink`, from a thread.
    ///
    /// # Errors
    ///
    /// Never; the thread is started with the first line.
    pub fn start_with(sink: Sink) -> io::Result<Self> {
        Ok(Self {
            shared: Arc::new(Shared {
                state: Mutex::new(State {
                    lines: VecDeque::new(),
                    running: false,
                    closed: false,
                }),
                queued: Condvar::new(),
                sink: Mutex::new(sink),
                dropped: AtomicU64::new(0),
            }),
            pending: Pending::default(),
        })
    }

    /// Queues `text` at `level` and returns at once. The first line after a quiet time starts the thread that writes.
    pub fn say(&self, level: LogLevel, text: &str) {
        let line = Line {
            level,
            text: text.to_owned(),
            _written: self.pending.begin(),
        };
        let mut state = lock(&self.shared.state);
        if state.lines.len() >= CAPACITY {
            // The line is dropped here, which ends its write for `finished_within`.
            drop(state);
            self.shared.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        }
        state.lines.push_back(line);
        if state.running {
            self.shared.queued.notify_one();
            return;
        }
        state.running = true;
        let shared = Arc::clone(&self.shared);
        if std::thread::Builder::new()
            .name("bingux-log".to_owned())
            .spawn(move || write_lines(&shared))
            .is_err()
        {
            // No thread: the line waits in the queue for the next line to try again.
            state.running = false;
        }
    }

    /// Waits up to `within` for the lines queued so far to be written; whether none is left.
    #[must_use]
    pub fn finished_within(&self, within: Duration) -> bool {
        self.pending.finished_within(within)
    }

    /// How many lines were dropped because the queue was full, since it was made.
    #[must_use]
    pub fn dropped(&self) -> u64 {
        self.shared.dropped.load(Ordering::Relaxed)
    }
}

impl Drop for Log {
    fn drop(&mut self) {
        lock(&self.shared.state).closed = true;
        self.shared.queued.notify_all();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The body of the thread: writes each line, and says how many were dropped while the log was away. Ends when the queue has been
/// empty for [`LINGER`], or the [`Log`] is gone and the queue is empty.
fn write_lines(shared: &Shared) {
    let mut sink = lock(&shared.sink);
    let mut said = 0;
    loop {
        let line = {
            let mut state = lock(&shared.state);
            loop {
                if let Some(line) = state.lines.pop_front() {
                    break line;
                }
                if state.closed {
                    state.running = false;
                    return;
                }
                let (held, waited) = shared
                    .queued
                    .wait_timeout(state, LINGER)
                    .unwrap_or_else(PoisonError::into_inner);
                state = held;
                if waited.timed_out() && state.lines.is_empty() {
                    state.running = false;
                    return;
                }
            }
        };
        (*sink)(line.level, &line.text);
        drop(line);
        let total = shared.dropped.load(Ordering::Relaxed);
        if total != said {
            (*sink)(
                LogLevel::Warn,
                &format!(
                    "shell: {} log lines were dropped because the log did not take them in time",
                    total - said
                ),
            );
            said = total;
        }
    }
}

thread_local! {
    /// The plugin's queue; every plugin library has its own copy of this module, so this is the plugin's.
    static CURRENT: RefCell<Option<Rc<Log>>> = const { RefCell::new(None) };
}

/// Makes the plugin's queue, from [`start`](crate::start). A thread that cannot be started leaves lines to be logged directly.
pub fn start(host: &Host) {
    match Log::start(host) {
        Ok(log) => install(Rc::new(log)),
        Err(error) => {
            #[allow(clippy::disallowed_methods)]
            host.log_at(
                LogLevel::Warn,
                &format!("shell: the log thread could not start ({error}); lines wait for the log"),
            );
        }
    }
}

/// Keeps `log` as the queue [`Say::say`] uses.
pub fn install(log: Rc<Log>) {
    CURRENT.with(|current| *current.borrow_mut() = Some(log));
}

/// The generation retires: the queued lines get [`FINISH_WAIT`] to be written, and the queue is let go (its thread ends once it
/// has written what is left; the drop does not wait for it).
pub fn finish() {
    let log = CURRENT.with(|current| current.borrow_mut().take());
    if let Some(log) = log {
        let _ = log.finished_within(FINISH_WAIT);
    }
}

/// `log_at` for the plugin thread: a line that does not wait for the log (see the module's note).
pub trait Say {
    /// Logs `text` at `level`.
    fn say(&self, level: LogLevel, text: &str);

    /// Logs `text` at the info level.
    fn note(&self, text: &str) {
        self.say(LogLevel::Info, text);
    }
}

impl Say for Host {
    fn say(&self, level: LogLevel, text: &str) {
        let queued = CURRENT.with(|current| {
            current.borrow().as_ref().map(|log| {
                log.say(level, text);
            })
        });
        if queued.is_none() {
            #[allow(clippy::disallowed_methods)]
            self.log_at(level, text);
        }
    }
}

impl Say for Gnoblin {
    fn say(&self, level: LogLevel, text: &str) {
        self.host().say(level, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::sync::{Mutex, PoisonError};
    use std::time::Instant;

    /// The lines a recorder sink has been given.
    type Recorded = Arc<Mutex<Vec<(LogLevel, String)>>>;

    /// A sink that keeps what it is given.
    fn recorder() -> (Sink, Recorded) {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let kept = Arc::clone(&lines);
        let sink: Sink = Box::new(move |level, text| {
            kept.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((level, text.to_owned()));
        });
        (sink, lines)
    }

    /// How long a test waits for a thread that has nothing in its way: far more than it needs.
    const WITHIN: Duration = Duration::from_secs(30);

    #[test]
    fn lines_are_written_in_the_order_they_were_said() {
        let (sink, lines) = recorder();
        let log = Log::start_with(sink).unwrap();
        for number in 0..20 {
            log.say(LogLevel::Info, &format!("line {number}"));
        }
        assert!(log.finished_within(WITHIN), "the thread wrote them all");
        let lines = lines.lock().unwrap();
        let expected: Vec<String> = (0..20).map(|number| format!("line {number}")).collect();
        assert_eq!(
            lines
                .iter()
                .map(|(_, text)| text.clone())
                .collect::<Vec<_>>(),
            expected
        );
        assert!(lines.iter().all(|(level, _)| *level == LogLevel::Info));
    }

    #[test]
    fn a_log_that_does_not_take_lines_never_holds_the_caller() {
        // The sink waits for a release that comes after the test has said more lines than the queue holds.
        let (release, released) = mpsc::channel::<()>();
        let (sink, lines) = recorder();
        let mut inner = sink;
        let log = Log::start_with(Box::new(move |level, text| {
            let _ = released.recv_timeout(WITHIN);
            inner(level, text);
        }))
        .unwrap();
        let begun = Instant::now();
        for number in 0..CAPACITY * 3 {
            log.say(LogLevel::Warn, &format!("line {number}"));
        }
        assert!(
            begun.elapsed() < Duration::from_secs(5),
            "saying never waited for the sink"
        );
        assert!(
            log.dropped() >= (CAPACITY as u64) * 2 - 1,
            "the lines past the queue were dropped and counted: {}",
            log.dropped()
        );
        for _ in 0..CAPACITY * 3 + 4 {
            let _ = release.send(());
        }
        assert!(log.finished_within(WITHIN));
        let texts: Vec<String> = lines
            .lock()
            .unwrap()
            .iter()
            .map(|(_, text)| text.clone())
            .collect();
        assert!(
            texts
                .iter()
                .any(|text| text.contains("log lines were dropped")),
            "the count is logged once the log takes lines again: {texts:?}"
        );
    }

    #[test]
    fn a_dropped_line_does_not_count_as_in_flight() {
        let (release, released) = mpsc::channel::<()>();
        let log = Log::start_with(Box::new(move |_, _| {
            let _ = released.recv_timeout(WITHIN);
        }))
        .unwrap();
        for _ in 0..CAPACITY + 8 {
            log.say(LogLevel::Info, "x");
        }
        for _ in 0..CAPACITY + 16 {
            let _ = release.send(());
        }
        assert!(
            log.finished_within(WITHIN),
            "lines that were dropped are not waited for"
        );
    }
}
