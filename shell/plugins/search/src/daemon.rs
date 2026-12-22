//! The connection to `bingux-searchd` (`SearchSocket.qml`): one thread that connects, reads records and reconnects, and the
//! calls the plugin thread makes to send.
//!
//! The plugin thread never waits on the socket. A reader thread owns the connection: it connects to
//! `$XDG_RUNTIME_DIR/bingux/search-v1.sock`, tells the plugin ([`Event::State`]) and gives it each record ([`Event::Record`]),
//! waking the shell for each. A connection that closes or sends a record the protocol does not allow is dropped and made again
//! after 250 ms, then 500 ms, doubling to 5 s; a valid record sets the delay back. Without `XDG_RUNTIME_DIR` the state stays
//! `Unavailable` and nothing is retried. Sends go straight from the plugin thread to the socket, a record at a time, under a
//! short write timeout, so a daemon that stops reading cannot hold the shell.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bingux_shell_host::{LateWaker, Stop, Worker};

use crate::protocol::{
    self, MAX_RECORD_BYTES, Record, activate_record, cancel_record, is_valid_query,
    is_valid_request_id, is_valid_result_id, query_record,
};

/// How long a write may wait for a daemon that does not read.
const WRITE_TIMEOUT: Duration = Duration::from_millis(250);
/// The first reconnect delay, and the longest.
const FIRST_DELAY: Duration = Duration::from_millis(250);
const LONGEST_DELAY: Duration = Duration::from_secs(5);

/// Where the daemon's connection is (`SearchSocket.connectionState`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// There is no socket to try, or the daemon sent what the protocol does not allow.
    Unavailable,
    /// Not connected; trying again.
    Connecting,
    /// Connected.
    Ready,
}

/// What the reader thread tells the plugin.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    State(State),
    Record(Record),
}

/// What the plugin sends. The model talks to this, so a test can stand in for the daemon.
pub trait Wire {
    /// Sends a query; the id of the request, or `None` when it was not sent.
    fn query(&mut self, text: &str, limit: u32) -> Option<String>;
    /// Sends an activation; the id of the request, or `None` when it was not sent.
    fn activate(&mut self, result_id: &str) -> Option<String>;
    /// Cancels a request.
    fn cancel(&mut self, request_id: &str);
}

struct Shared {
    writer: Mutex<Option<UnixStream>>,
    events: Mutex<Vec<Event>>,
    sequence: AtomicU32,
}

/// The daemon's socket.
pub struct Daemon {
    shared: Arc<Shared>,
    state: State,
    /// The reader thread, stopped and joined when the daemon is dropped, which is when the plugin's generation retires.
    _reader: Option<Worker>,
}

/// The socket the daemon listens on, or `None` without a runtime directory.
pub fn default_socket() -> Option<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").filter(|dir| !dir.is_empty())?;
    Some(PathBuf::from(runtime).join("bingux/search-v1.sock"))
}

fn base36(mut value: u64) -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if value == 0 {
        return "0".to_owned();
    }
    let mut digits = Vec::new();
    while value > 0 {
        digits.push(DIGITS[(value % 36) as usize]);
        value /= 36;
    }
    digits.reverse();
    String::from_utf8_lossy(&digits).into_owned()
}

impl Daemon {
    /// A connection to `socket` (none: no daemon to talk to), kept alive by its own thread. `waker` is called from that
    /// thread when there is something to [`take`](Self::take).
    pub fn connect(socket: Option<PathBuf>, waker: LateWaker) -> Self {
        let shared = Arc::new(Shared {
            writer: Mutex::new(None),
            events: Mutex::new(Vec::new()),
            sequence: AtomicU32::new(0),
        });
        let state = if socket.is_some() {
            State::Connecting
        } else {
            State::Unavailable
        };
        let reader = socket.and_then(|path| {
            let seen = Arc::clone(&shared);
            let closing = Arc::clone(&shared);
            Worker::spawn(
                "search-daemon",
                // A reader blocked in a read ends when the socket is shut down under it.
                move || close(&closing),
                move |stop| run(&path, &seen, &waker, stop),
            )
            .ok()
        });
        Self {
            shared,
            state,
            _reader: reader,
        }
    }

    /// The state as of the last events taken.
    pub fn state(&self) -> State {
        self.state
    }

    /// The events since the last call, in order.
    pub fn take(&mut self) -> Vec<Event> {
        let events =
            std::mem::take(&mut *self.shared.events.lock().unwrap_or_else(|e| e.into_inner()));
        for event in &events {
            if let Event::State(state) = event {
                self.state = *state;
            }
        }
        events
    }

    fn next_id(&self, prefix: &str) -> String {
        let sequence = self.shared.sequence.fetch_add(1, Ordering::Relaxed) % 1_000_000;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as u64);
        format!("{prefix}-{}-{}", base36(now), base36(u64::from(sequence)))
    }

    fn write(&self, line: &str) -> bool {
        if line.len() + 1 > MAX_RECORD_BYTES {
            return false;
        }
        let mut writer = self.shared.writer.lock().unwrap_or_else(|e| e.into_inner());
        let Some(stream) = writer.as_mut() else {
            return false;
        };
        let mut record = String::with_capacity(line.len() + 1);
        record.push_str(line);
        record.push('\n');
        stream.write_all(record.as_bytes()).is_ok()
    }
}

impl Wire for Daemon {
    fn query(&mut self, text: &str, limit: u32) -> Option<String> {
        if !is_valid_query(text) || !(1..=50).contains(&limit) {
            return None;
        }
        let id = self.next_id("q");
        self.write(&query_record(&id, text, limit)).then_some(id)
    }

    fn activate(&mut self, result_id: &str) -> Option<String> {
        if !is_valid_result_id(result_id) {
            return None;
        }
        let id = self.next_id("a");
        self.write(&activate_record(&id, result_id)).then_some(id)
    }

    fn cancel(&mut self, request_id: &str) {
        if is_valid_request_id(request_id) {
            self.write(&cancel_record(request_id));
        }
    }
}

/// Shuts the connection down, which ends a read that waits on it.
fn close(shared: &Shared) {
    if let Some(stream) = shared
        .writer
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
    {
        let _ = stream.shutdown(std::net::Shutdown::Both);
    }
}

fn publish(shared: &Shared, waker: &LateWaker, event: Event) {
    shared
        .events
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(event);
    waker.wake();
}

/// The reader thread: connect, read until the connection ends, wait, again.
fn run(path: &Path, shared: &Shared, waker: &LateWaker, stop: &Stop) {
    let mut delay = FIRST_DELAY;
    while !stop.is_set() {
        match UnixStream::connect(path) {
            Ok(stream) => {
                let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
                if let Ok(writer) = stream.try_clone() {
                    *shared.writer.lock().unwrap_or_else(|e| e.into_inner()) = Some(writer);
                    publish(shared, waker, Event::State(State::Ready));
                    if stop.is_set() {
                        // Stopped between the last look and the connection: nothing else would end the read.
                        close(shared);
                    }
                    let rejected = read_records(stream, shared, waker, stop, &mut delay);
                    shared
                        .writer
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .take();
                    let state = if rejected {
                        State::Unavailable
                    } else {
                        State::Connecting
                    };
                    publish(shared, waker, Event::State(state));
                }
            }
            Err(_) => publish(shared, waker, Event::State(State::Connecting)),
        }
        if stop.sleep(delay) {
            return;
        }
        delay = (delay * 2).min(LONGEST_DELAY);
    }
}

/// Reads records until the connection ends. Returns whether it ended because the daemon sent a record that is not allowed.
fn read_records(
    stream: UnixStream,
    shared: &Shared,
    waker: &LateWaker,
    stop: &Stop,
    delay: &mut Duration,
) -> bool {
    let mut reader = BufReader::new(stream);
    let mut line = Vec::new();
    loop {
        line.clear();
        // One byte over the limit tells a record that is too long from one that ends exactly at it.
        let mut limited = reader.by_ref().take(MAX_RECORD_BYTES as u64 + 2);
        match limited.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return false,
            Ok(_) => {}
        }
        if stop.is_set() {
            return false;
        }
        if line.last() == Some(&b'\n') {
            line.pop();
        } else if line.len() > MAX_RECORD_BYTES {
            return true;
        } else {
            // The connection ended in the middle of a record.
            return false;
        }
        let Ok(text) = std::str::from_utf8(&line) else {
            return true;
        };
        if text.is_empty() {
            continue;
        }
        match protocol::parse(text) {
            Ok(record) => {
                *delay = FIRST_DELAY;
                if record != Record::Ignored {
                    publish(shared, waker, Event::Record(record));
                }
            }
            Err(protocol::Rejected) => return true,
        }
    }
}
