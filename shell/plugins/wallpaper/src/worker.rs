//! The threads the plugin does its slow work on: finding out which picture is wanted, and decoding it.
//!
//! The plugin's own thread paints and answers the compositor; it never reads a file, runs `gsettings` or `magick`, or waits on
//! an image decoder. Two threads do, and hand each answer back with a [`Poster`], which runs it on the plugin's thread.
//!
//! - The **source** thread reads `bingux.toml` when it starts and again whenever the file changes (it looks at the file's time and
//!   size twice a second), and, when `desktop.wallpaper` is not what it was, resolves it to a file ([`crate::source`]).
//! - The **decode** thread covers an output's pixels with a file ([`crate::decode`]), one request at a time, newest last.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use bingux_shell_host::Worker;
use gnoblin::{LogLevel, Poster};

use crate::decode::cover_file;
use crate::source::{self, Resolved};
use crate::stage::Ticket;
use crate::surface::Backend;

/// How often the preferences file is looked at.
const POLL: Duration = Duration::from_millis(500);

/// What the decode thread is asked.
struct Request {
    ticket: Ticket,
    path: PathBuf,
}

/// The threads, from the plugin's side.
///
/// Dropping it stops and joins both threads ([`Worker`]): the source thread sleeps on its stop flag, and the decode thread's
/// channel is closed. A decode in progress cannot be interrupted, so the join waits for it up to the host's limit and its answer
/// is not posted.
pub struct Workers {
    decode: Arc<Mutex<Option<Sender<Request>>>>,
    _decode: Worker,
    _source: Worker,
}

/// A file's modification time and size: what tells that it changed.
fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

impl Workers {
    /// Starts the threads. Their answers reach [`crate::resolved`] and [`crate::decoded`] on the plugin's thread.
    ///
    /// # Errors
    ///
    /// A thread could not be started.
    pub fn start(poster: Poster) -> std::io::Result<Self> {
        let (decode, requests) = mpsc::channel::<Request>();
        let decode = Arc::new(Mutex::new(Some(decode)));
        let closer = Arc::clone(&decode);
        let decode_poster = poster;
        let decoding = Worker::spawn(
            "wallpaper-decode",
            move || {
                closer.lock().unwrap_or_else(PoisonError::into_inner).take();
            },
            move |stop| {
                let poster = decode_poster;
                while let Ok(mut request) = requests.recv() {
                    // Only the newest request of a burst is worth the time.
                    while let Ok(newer) = requests.try_recv() {
                        request = newer;
                    }
                    let Request { ticket, path } = request;
                    let started = Instant::now();
                    let result = cover_file(&path, ticket.pixels.0, ticket.pixels.1)
                        .map(Arc::new)
                        .map_err(|error| error.to_string());
                    match &result {
                        Ok(_) => poster.log_at(
                            LogLevel::Info,
                            &format!(
                                "wallpaper: {} decoded at {}x{} in {} ms",
                                path.display(),
                                ticket.pixels.0,
                                ticket.pixels.1,
                                started.elapsed().as_millis()
                            ),
                        ),
                        Err(error) => poster.log_at(
                            LogLevel::Warn,
                            &format!("wallpaper: the picture could not be made: {error}"),
                        ),
                    }
                    if stop.is_set() {
                        break;
                    }
                    let _ = poster.post(move |_| crate::decoded(ticket, result, Instant::now()));
                }
            },
        )?;
        let sourcing = Worker::spawn(
            "wallpaper-source",
            || {},
            move |stop| {
                let file = source::preferences_file();
                let mut seen = None;
                let mut setting: Option<String> = None;
                let mut first = true;
                while !stop.is_set() {
                    let now = stamp(&file);
                    if first || now != seen {
                        seen = now;
                        let wanted = match source::configured() {
                            Ok(wanted) => Some(wanted),
                            Err(error) => {
                                poster.log_at(
                                    LogLevel::Warn,
                                    &format!(
                                        "wallpaper: the preferences could not be read: {error}"
                                    ),
                                );
                                // A file that does not read keeps what the desktop shows; at the start there is nothing to keep.
                                first.then(String::new)
                            }
                        };
                        if let Some(wanted) = wanted
                            && setting.as_ref() != Some(&wanted)
                        {
                            let resolved = source::resolve(&wanted).unwrap_or_else(|error| {
                                poster.log_at(
                                    LogLevel::Warn,
                                    &format!("wallpaper: no picture: {error}"),
                                );
                                Resolved::None
                            });
                            setting = Some(wanted);
                            let _ = poster.post(move |_| crate::resolved(resolved, Instant::now()));
                        }
                        first = false;
                    }
                    if stop.sleep(POLL) {
                        break;
                    }
                }
            },
        )?;
        Ok(Self {
            decode,
            _decode: decoding,
            _source: sourcing,
        })
    }
}

impl Backend for Workers {
    fn decode(&self, ticket: Ticket, path: PathBuf) {
        if let Some(decode) = self
            .decode
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            let _ = decode.send(Request { ticket, path });
        }
    }
}
