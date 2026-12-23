//! The unix socket to bsm, on a thread of its own: newline-delimited JSON, one object a line, at most 64 KiB (`bsm/proto/src/control.rs`).
//!
//! The thread connects, reports what it reads and tries again a second after the connection fails or ends, for as long as the
//! program runs: bsm may start after the greeter, and it may go away and come back. Writes come from the program's thread, to a
//! clone of the stream with a write timeout, so a bsm that stops reading cannot hold the screen.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::machine::MAX_LINE;

/// How long to wait before connecting again.
const RECONNECT: Duration = Duration::from_secs(1);
/// How long a write may take.
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);

/// What the connection reports.
#[derive(Debug)]
pub enum Event {
    /// The socket is up.
    Connected,
    /// The socket ended.
    Disconnected,
    /// One line, without its newline. A line over the limit is reported empty: the receiver logs that it dropped one.
    Line(Vec<u8>),
}

/// The write side of the connection.
#[derive(Clone)]
pub struct Link {
    writer: Arc<Mutex<Option<UnixStream>>>,
}

impl Link {
    /// Starts the connection thread. `report` is called for every event and returns whether the program still listens.
    pub fn start(path: PathBuf, report: impl Fn(Event) -> bool + Send + 'static) -> Self {
        let writer: Arc<Mutex<Option<UnixStream>>> = Arc::new(Mutex::new(None));
        let shared = Arc::clone(&writer);
        std::thread::spawn(move || {
            loop {
                if let Ok(stream) = UnixStream::connect(&path) {
                    if let Ok(write_half) = stream.try_clone() {
                        let _ = write_half.set_write_timeout(Some(WRITE_TIMEOUT));
                        if let Ok(mut slot) = shared.lock() {
                            *slot = Some(write_half);
                        }
                        if !report(Event::Connected) {
                            return;
                        }
                        read_lines(stream, &report);
                        if let Ok(mut slot) = shared.lock() {
                            *slot = None;
                        }
                        if !report(Event::Disconnected) {
                            return;
                        }
                    }
                }
                std::thread::sleep(RECONNECT);
            }
        });
        Self { writer }
    }

    /// Writes `bytes` (a line with its newline). `false` when there is no connection or the write failed.
    pub fn write(&self, bytes: &[u8]) -> bool {
        let Ok(mut slot) = self.writer.lock() else {
            return false;
        };
        match slot.as_mut() {
            Some(stream) => stream
                .write_all(bytes)
                .and_then(|()| stream.flush())
                .is_ok(),
            None => false,
        }
    }
}

/// Reads lines of at most [`MAX_LINE`] bytes until the stream ends; a longer line is skipped to its end and reported as an
/// empty one.
fn read_lines(stream: UnixStream, report: &impl Fn(Event) -> bool) {
    let mut reader = BufReader::new(stream);
    let mut line = Vec::new();
    loop {
        line.clear();
        let Ok(read) = (&mut reader)
            .take(MAX_LINE as u64 + 2)
            .read_until(b'\n', &mut line)
        else {
            return;
        };
        if read == 0 {
            return;
        }
        if line.ends_with(b"\n") {
            line.pop();
            if !report(Event::Line(std::mem::take(&mut line))) {
                return;
            }
            continue;
        }
        if line.len() <= MAX_LINE {
            // The stream ended in the middle of a line.
            return;
        }
        // Over the limit: skip what is left of the line.
        loop {
            line.clear();
            let Ok(read) = (&mut reader)
                .take(MAX_LINE as u64)
                .read_until(b'\n', &mut line)
            else {
                return;
            };
            if read == 0 {
                return;
            }
            if line.ends_with(b"\n") {
                break;
            }
        }
        if !report(Event::Line(Vec::new())) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;
    use std::sync::mpsc;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("bingux-greeter-link-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a scratch directory");
        dir.join("control.sock")
    }

    #[test]
    fn it_reports_lines_writes_back_and_connects_again() {
        let path = scratch("lines");
        let listener = UnixListener::bind(&path).expect("a listener");
        let (sender, receiver) = mpsc::channel();
        let link = Link::start(path.clone(), move |event| sender.send(event).is_ok());

        let (mut server, _) = listener.accept().expect("a connection");
        assert!(matches!(
            receiver.recv_timeout(Duration::from_secs(5)),
            Ok(Event::Connected)
        ));
        server
            .write_all(b"{\"type\":\"a\"}\n{\"type\":")
            .expect("a write");
        server.write_all(b"\"b\"}\n").expect("a write");
        let first = receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("a line");
        let second = receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("a line");
        assert!(matches!(&first, Event::Line(text) if text == b"{\"type\":\"a\"}"));
        assert!(matches!(&second, Event::Line(text) if text == b"{\"type\":\"b\"}"));

        assert!(link.write(b"hello\n"));
        let mut got = [0_u8; 6];
        server.read_exact(&mut got).expect("what the greeter wrote");
        assert_eq!(&got, b"hello\n");

        drop(server);
        assert!(matches!(
            receiver.recv_timeout(Duration::from_secs(5)),
            Ok(Event::Disconnected)
        ));
        assert!(!link.write(b"nobody\n"), "no connection, no write");
        let (_again, _) = listener.accept().expect("the greeter connects again");
        assert!(matches!(
            receiver.recv_timeout(Duration::from_secs(5)),
            Ok(Event::Connected)
        ));
    }

    #[test]
    fn a_line_over_the_limit_is_skipped_and_reported_empty() {
        let path = scratch("big");
        let listener = UnixListener::bind(&path).expect("a listener");
        let (sender, receiver) = mpsc::channel();
        let _link = Link::start(path, move |event| sender.send(event).is_ok());
        let (mut server, _) = listener.accept().expect("a connection");
        assert!(matches!(
            receiver.recv_timeout(Duration::from_secs(5)),
            Ok(Event::Connected)
        ));
        let mut big = vec![b'a'; MAX_LINE * 2 + 10];
        big.push(b'\n');
        big.extend_from_slice(b"{\"type\":\"ok\"}\n");
        server.write_all(&big).expect("a write");
        assert!(
            matches!(&receiver.recv_timeout(Duration::from_secs(5)), Ok(Event::Line(text)) if text.is_empty())
        );
        assert!(
            matches!(&receiver.recv_timeout(Duration::from_secs(5)), Ok(Event::Line(text)) if text == b"{\"type\":\"ok\"}")
        );
    }
}
