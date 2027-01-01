//! The worker that reads `metrics-v1.sock`.
//!
//! [`run`] connects, reads one JSON record a line, and reconnects with a backoff of 250 ms doubling to 5 s. A record that does
//! not match the contract drops the connection, as does a feed that stops sampling for five seconds (`Metrics.qml`). It blocks,
//! so a caller runs it on a thread of its own and hands each [`Message`] to whatever queue its program reads.

use std::io::{BufRead, BufReader, Read};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::record::{Detail, LARGEST_RECORD, Record, parse_with};

/// How long a sample stays good (`Metrics.available`).
pub const FRESH: Duration = Duration::from_secs(5);
/// The first wait before a new connection, which doubles up to [`FRESH`].
const FIRST_BACKOFF: Duration = Duration::from_millis(250);

/// What the worker tells its caller.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Record(Box<Record>),
    /// The connection is gone, was refused, or went stale: the feed is unavailable until a record arrives.
    Down,
}

/// The socket's path, if the session has a runtime directory.
pub fn socket_path(runtime_dir: Option<&str>) -> Option<PathBuf> {
    runtime_dir
        .filter(|dir| !dir.is_empty())
        .map(|dir| PathBuf::from(dir).join("bingux/metrics-v1.sock"))
}

/// How a connection is read.
#[derive(Clone, Copy)]
struct Reading {
    /// How long a connection may go without a new sample before it is dropped.
    fresh_for: Duration,
    detail: Detail,
}

/// One connection's life: `false` when the caller is gone. The connection is dropped when `fresh_for` has passed without a new
/// sample, whether the daemon stays silent or repeats an old one.
fn session(
    path: &Path,
    sink: &mut impl FnMut(Message) -> bool,
    backoff: &mut Duration,
    reading: Reading,
) -> bool {
    let Ok(stream) = UnixStream::connect(path) else {
        return true;
    };
    let mut fresh = Instant::now();
    let mut last_sample: Option<i64> = None;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    loop {
        let left = reading
            .fresh_for
            .saturating_sub(fresh.elapsed())
            .max(Duration::from_millis(1));
        if reader.get_ref().set_read_timeout(Some(left)).is_err() {
            return true;
        }
        line.clear();
        // One byte more than the largest record, so that a longer one is noticed and not read to its end.
        let most = LARGEST_RECORD as u64 + 1;
        match reader.by_ref().take(most).read_line(&mut line) {
            Ok(0) | Err(_) => return true,
            Ok(_) => {}
        }
        let Some(record) = parse_with(line.trim_end(), reading.detail) else {
            return true;
        };
        *backoff = FIRST_BACKOFF;
        if record.sampled_at.is_none() || record.sampled_at != last_sample {
            last_sample = record.sampled_at;
            fresh = Instant::now();
        }
        if !sink(Message::Record(Box::new(record))) {
            return false;
        }
    }
}

/// Reads the feed at `path` until `sink` returns `false`, which it does when nobody reads its messages any more. `detail` is how
/// much of each record the caller keeps.
pub fn run(path: &Path, detail: Detail, mut sink: impl FnMut(Message) -> bool) {
    let reading = Reading {
        fresh_for: FRESH,
        detail,
    };
    let mut backoff = FIRST_BACKOFF;
    loop {
        if !session(path, &mut sink, &mut backoff, reading) || !sink(Message::Down) {
            return;
        }
        std::thread::sleep(backoff);
        backoff = (backoff * 2).min(FRESH);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::net::UnixListener;

    fn record(cpu: f64, sampled: u32) -> String {
        format!(
            r#"{{"protocolVersion":1,"type":"metrics","cpuPercent":{cpu},"memoryTotalBytes":1000,"memoryUsedBytes":500,"networkReceiveBytesPerSecond":null,"networkTransmitBytesPerSecond":null,"extra":{{"sampledAtMs":{sampled}}}}}"#
        )
    }

    /// A daemon that serves `lines` to the first client and then closes the connection.
    fn serve(directory: &Path, lines: Vec<String>) -> (PathBuf, std::thread::JoinHandle<()>) {
        let path = directory.join("metrics-v1.sock");
        let listener = UnixListener::bind(&path).expect("a socket");
        let thread = std::thread::spawn(move || {
            let (mut client, _) = listener.accept().expect("a client");
            for line in lines {
                client.write_all(line.as_bytes()).expect("a write");
                client.write_all(b"\n").expect("a write");
            }
        });
        (path, thread)
    }

    #[test]
    fn the_records_come_in_order_and_the_close_is_down() {
        let directory = tempfile::tempdir().expect("a directory");
        let (path, server) = serve(directory.path(), vec![record(10.0, 1), record(20.0, 2)]);
        let mut seen = Vec::new();
        run(&path, Detail::Everything, |message| {
            seen.push(message);
            seen.len() < 3
        });
        server.join().expect("the server");
        let cpus: Vec<Option<f64>> = seen
            .iter()
            .map(|message| match message {
                Message::Record(record) => record.sample.cpu,
                Message::Down => None,
            })
            .collect();
        assert_eq!(cpus, [Some(10.0), Some(20.0), None]);
        assert_eq!(seen[2], Message::Down);
    }

    #[test]
    fn a_record_against_the_contract_drops_the_connection() {
        let directory = tempfile::tempdir().expect("a directory");
        let (path, server) = serve(directory.path(), vec!["not json".to_owned()]);
        let mut seen = Vec::new();
        run(&path, Detail::Everything, |message| {
            seen.push(message);
            false
        });
        server.join().expect("the server");
        assert_eq!(seen, [Message::Down]);
    }

    #[test]
    fn no_daemon_is_down() {
        let directory = tempfile::tempdir().expect("a directory");
        let mut seen = Vec::new();
        run(
            &directory.path().join("nothing.sock"),
            Detail::Everything,
            |message| {
                seen.push(message);
                false
            },
        );
        assert_eq!(seen, [Message::Down]);
    }

    #[test]
    fn the_socket_lives_in_the_runtime_directory() {
        assert_eq!(socket_path(None), None);
        assert_eq!(socket_path(Some("")), None);
        assert_eq!(
            socket_path(Some("/run/user/1000")),
            Some(PathBuf::from("/run/user/1000/bingux/metrics-v1.sock"))
        );
    }

    #[test]
    fn a_feed_that_repeats_one_sample_goes_stale_like_a_silent_one() {
        let directory = tempfile::tempdir().expect("a directory");
        let path = directory.path().join("metrics-v1.sock");
        let listener = UnixListener::bind(&path).expect("a socket");
        // The daemon re-sends its latest record every 20 ms for three seconds: a record comes before any read could end the wait,
        // and only the sample's age says the feed is stale.
        let server = std::thread::spawn(move || {
            let (mut client, _) = listener.accept().expect("a client");
            let line = format!("{}\n", record(10.0, 1));
            let end = Instant::now() + Duration::from_secs(3);
            while Instant::now() < end && client.write_all(line.as_bytes()).is_ok() {
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let started = Instant::now();
        let mut records = 0;
        let mut backoff = FIRST_BACKOFF;
        let alive = session(
            &path,
            &mut |message| {
                records += usize::from(matches!(message, Message::Record(_)));
                true
            },
            &mut backoff,
            Reading {
                fresh_for: Duration::from_millis(200),
                detail: Detail::Everything,
            },
        );
        let waited = started.elapsed();
        server.join().expect("the server");
        assert!(alive, "the caller is still there");
        assert!(records >= 1, "the sample itself was passed on");
        assert!(
            waited < Duration::from_millis(2000),
            "the connection was dropped 200 ms after the only sample, not when the daemon stopped: {waited:?}"
        );
    }
}
