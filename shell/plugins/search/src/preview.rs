//! The preview worker (`PreviewService.qml`, `DocumentPreviewRequest.qml`) and what it says about a file.
//!
//! A persistent Python helper (`preview-document.py serve`, or `$BINGUX_PREVIEW_HELPER serve`) answers lines of JSON on its
//! pipes: `{"op":"request","id":N,"args":[mode, path, ...]}`, `{"op":"cancel","id":N}` and `{"op":"preload","paths":[...]}` in,
//! `{"ready":true}`, `{"id":N,"data":{...}}` and `{"preloaded":path}` out. A thread owns the process: it starts it, replays
//! the requests made before it was ready, fails the ones it left behind when it exits and starts it again after 500 ms.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use bingux_shell_host::{LateWaker, Stop};
use serde_json::{Value, json};

/// What a request that was left behind says when the worker stops.
pub const STOPPED: &str = "The preview service stopped. Try this file again.";

/// How long a stopped worker waits before it is started again.
const RESTART: Duration = Duration::from_millis(500);

struct Shared {
    /// The requests sent or waiting to be sent, by id, for a worker that was not ready yet or stopped.
    pending: Mutex<BTreeMap<u64, Value>>,
    events: Mutex<Vec<(u64, Value)>>,
    writer: Mutex<Option<ChildStdin>>,
    ready: AtomicBool,
    preload: Mutex<Vec<String>>,
    serial: AtomicU64,
    /// The process, so the retiring plugin can end it while the thread waits on its pipe.
    child: Mutex<Option<Child>>,
}

/// The worker.
pub struct Worker {
    shared: Arc<Shared>,
    /// The thread that owns the process, stopped and joined when the worker is dropped, which is when the plugin's generation
    /// retires; the process is killed first so a thread that waits on its pipe ends at once.
    _thread: Option<bingux_shell_host::Worker>,
}

/// The command that starts the worker: `$BINGUX_PREVIEW_HELPER serve`, else the Python helper in the folder `dir` names, else
/// `$BINGUX_HELPER_DIR` (an override), else the one installed beside the plugin (`bingux_shell_host::install`).
pub fn helper_command(dir: Option<&str>) -> Option<Vec<String>> {
    if let Some(helper) = std::env::var("BINGUX_PREVIEW_HELPER")
        .ok()
        .filter(|helper| !helper.is_empty())
    {
        return Some(vec![helper, "serve".to_owned()]);
    }
    let dir = dir
        .map(str::to_owned)
        .or_else(bingux_shell_host::install::helper_dir)
        .filter(|dir| !dir.is_empty())?;
    let python = std::env::var("BINGUX_PYTHON")
        .ok()
        .filter(|python| !python.is_empty())
        .unwrap_or_else(|| "python3".to_owned());
    Some(vec![
        python,
        "-u".to_owned(),
        format!("{dir}/preview-document.py"),
        "serve".to_owned(),
    ])
}

impl Worker {
    /// Starts the worker thread for `command`. With none, every request fails at once.
    pub fn start(command: Option<Vec<String>>, waker: LateWaker) -> Self {
        let shared = Arc::new(Shared {
            pending: Mutex::new(BTreeMap::new()),
            events: Mutex::new(Vec::new()),
            writer: Mutex::new(None),
            ready: AtomicBool::new(false),
            preload: Mutex::new(Vec::new()),
            serial: AtomicU64::new(0),
            child: Mutex::new(None),
        });
        let thread = command.and_then(|command| {
            let seen = Arc::clone(&shared);
            let closing = Arc::clone(&shared);
            bingux_shell_host::Worker::spawn(
                "search-preview",
                move || {
                    closing
                        .writer
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .take();
                    if let Some(child) = closing
                        .child
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .as_mut()
                    {
                        let _ = child.kill();
                    }
                },
                move |stop| run(&command, &seen, &waker, stop),
            )
            .ok()
        });
        Self {
            shared,
            _thread: thread,
        }
    }

    fn send(&self, message: &Value) {
        let mut writer = self.shared.writer.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(stream) = writer.as_mut() {
            let mut line = message.to_string();
            line.push('\n');
            let _ = stream.write_all(line.as_bytes());
            let _ = stream.flush();
        }
    }

    /// Asks for `args` (`["info", path]`, `["page", path, index, width]`, `["table", path, name, offset]`); the id of the request.
    pub fn request(&self, args: Vec<String>) -> u64 {
        let id = self.shared.serial.fetch_add(1, Ordering::Relaxed) + 1;
        let message = json!({"op": "request", "id": id, "args": args});
        self.shared
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, message.clone());
        if self.shared.ready.load(Ordering::Acquire) {
            self.send(&message);
        }
        id
    }

    /// Withdraws a request; the worker stops work nobody wants.
    pub fn cancel(&self, id: u64) {
        let was = self
            .shared
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&id);
        if was.is_some() && self.shared.ready.load(Ordering::Acquire) {
            self.send(&json!({"op": "cancel", "id": id}));
        }
    }

    /// Prepares these files' previews in advance.
    pub fn preload(&self, paths: Vec<String>) {
        *self
            .shared
            .preload
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = paths.clone();
        if self.shared.ready.load(Ordering::Acquire) {
            self.send(&json!({"op": "preload", "paths": paths}));
        }
    }

    /// The answers since the last call: the request's id and its data.
    pub fn take(&self) -> Vec<(u64, Value)> {
        std::mem::take(&mut *self.shared.events.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

fn answer(shared: &Shared, waker: &LateWaker, id: u64, data: Value) {
    shared
        .events
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push((id, data));
    waker.wake();
}

fn run(command: &[String], shared: &Shared, waker: &LateWaker, stop: &Stop) {
    while !stop.is_set() {
        let Some((program, arguments)) = command.split_first() else {
            return;
        };
        let child = Command::new(program)
            .args(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(mut child) = child {
            let pipes = (child.stdin.take(), child.stdout.take());
            *shared.child.lock().unwrap_or_else(|e| e.into_inner()) = Some(child);
            if !stop.is_set() {
                serve(pipes, shared, waker);
            }
            end(shared);
        }
        shared.ready.store(false, Ordering::Release);
        shared
            .writer
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        let left: Vec<u64> =
            std::mem::take(&mut *shared.pending.lock().unwrap_or_else(|e| e.into_inner()))
                .into_keys()
                .collect();
        for id in left {
            answer(shared, waker, id, json!({"error": STOPPED}));
        }
        if stop.sleep(RESTART) {
            return;
        }
    }
}

/// Ends the process and collects it.
fn end(shared: &Shared) {
    let child = shared
        .child
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    if let Some(mut child) = child {
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn serve(pipes: (Option<ChildStdin>, Option<ChildStdout>), shared: &Shared, waker: &LateWaker) {
    let (Some(stdin), Some(stdout)) = pipes else {
        return;
    };
    *shared.writer.lock().unwrap_or_else(|e| e.into_inner()) = Some(stdin);
    for line in BufReader::new(stdout).lines() {
        let Ok(line) = line else {
            return;
        };
        let Ok(record) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if record.get("ready").is_some() {
            shared.ready.store(true, Ordering::Release);
            let messages: Vec<Value> = shared
                .pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .values()
                .cloned()
                .collect();
            let mut writer = shared.writer.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(stream) = writer.as_mut() {
                for message in messages {
                    let _ = writeln!(stream, "{message}");
                }
                let paths = shared
                    .preload
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                let _ = writeln!(stream, "{}", json!({"op": "preload", "paths": paths}));
                let _ = stream.flush();
            }
        } else if let Some(id) = record.get("id").and_then(Value::as_u64) {
            let known = shared
                .pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id)
                .is_some();
            if known {
                answer(
                    shared,
                    waker,
                    id,
                    record.get("data").cloned().unwrap_or(Value::Null),
                );
            }
        }
    }
}

// ---- what the worker says about a file --------------------------------------------------------------------------------

/// What kind of file the worker found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Pdf,
    Image,
    Animation,
    Text,
    Video,
    Audio,
    Database,
    Other,
}

/// The size of one page or picture, in the file's own pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageSize {
    pub width: f64,
    pub height: f64,
}

/// What the worker's `info` says about a file (`SearchPreview.qml:92-194`).
#[derive(Clone, Debug, PartialEq)]
pub struct Details {
    pub kind: FileKind,
    /// The file's type and its size in bytes.
    pub file_type: String,
    pub size_bytes: u64,
    /// Seconds since the epoch.
    pub created: Option<f64>,
    pub modified: f64,
    pub pages: Vec<PageSize>,
    /// The text of a text file, and the markup of a rendered one.
    pub text: String,
    pub rendered_text: Option<String>,
    pub plain: bool,
    pub truncated: bool,
    pub duration: Option<f64>,
    pub dimensions: Option<(u64, u64)>,
    pub codec: Option<String>,
    pub tables: Option<usize>,
    pub content_created: Option<f64>,
    pub resolution: Option<String>,
    pub colour_space: Option<String>,
    pub colour_profile: Option<String>,
    pub frontmatter: Vec<(String, String)>,
    pub frontmatter_warning: Option<String>,
    /// The first table of a database, which the `info` of it includes.
    pub table: Option<TableData>,
}

/// A page of a database table, as the worker's `table` request answers it (and as the `info` of a database includes it).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TableData {
    pub tables: Vec<String>,
    pub table: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub offset: usize,
    pub has_more: bool,
}

/// Reads a `table` answer.
///
/// # Errors
///
/// The worker said why there is no table.
pub fn table_of(data: &Value) -> Result<TableData, String> {
    if let Some(error) = data.get("error").and_then(Value::as_str) {
        return Err(error.to_owned());
    }
    let strings = |value: Option<&Value>| -> Vec<String> {
        value
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .map(|item| {
                        item.as_str()
                            .map_or_else(|| item.to_string(), str::to_owned)
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    Ok(TableData {
        tables: strings(data.get("tables")),
        table: data
            .get("table")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        columns: strings(data.get("columns")),
        rows: data
            .get("rows")
            .and_then(Value::as_array)
            .map(|rows| rows.iter().map(|row| strings(Some(row))).collect())
            .unwrap_or_default(),
        offset: data.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize,
        has_more: data
            .get("hasMore")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

/// Reads the answer to an `info` request: the details, or the error the worker gave.
///
/// # Errors
///
/// The worker said why there is no preview, or sent something that is not a description of a file.
pub fn details_of(data: &Value) -> Result<Details, String> {
    if let Some(error) = data.get("error").and_then(Value::as_str) {
        return Err(error.to_owned());
    }
    let kind = match data.get("kind").and_then(Value::as_str) {
        Some("pdf") => FileKind::Pdf,
        Some("image") => FileKind::Image,
        Some("animation") => FileKind::Animation,
        Some("text") => FileKind::Text,
        Some("video") => FileKind::Video,
        Some("audio") => FileKind::Audio,
        Some("database") => FileKind::Database,
        _ => FileKind::Other,
    };
    let file = data.get("file").ok_or("This file has no preview.")?;
    let number = |value: &Value, key: &str| value.get(key).and_then(Value::as_f64);
    let text = |value: &Value, key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    let date = |value: &Value| match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => parse_date(text),
        _ => None,
    };
    let pages = data
        .get("pages")
        .and_then(Value::as_array)
        .map(|pages| {
            pages
                .iter()
                .filter_map(|page| {
                    Some(PageSize {
                        width: number(page, "width")?,
                        height: number(page, "height")?,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let image = data.get("image").cloned().unwrap_or(Value::Null);
    let frontmatter = data
        .get("frontmatter")
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .map(|(key, value)| {
                    let shown = match value {
                        Value::String(text) => text.clone(),
                        other => other.to_string(),
                    };
                    (key.clone(), shown)
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Details {
        kind,
        file_type: text(file, "type").unwrap_or_default(),
        size_bytes: file.get("sizeBytes").and_then(Value::as_u64).unwrap_or(0),
        created: file.get("created").and_then(date),
        modified: file.get("modified").and_then(date).unwrap_or(0.0),
        pages,
        text: text(data, "text").unwrap_or_default(),
        rendered_text: text(data, "renderedText"),
        plain: data
            .get("format")
            .and_then(Value::as_str)
            .is_none_or(|format| format == "plain"),
        truncated: data
            .get("truncated")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        duration: number(data, "duration"),
        dimensions: data
            .get("width")
            .and_then(Value::as_u64)
            .zip(data.get("height").and_then(Value::as_u64)),
        codec: text(data, "codec"),
        tables: data.get("tables").and_then(Value::as_array).map(Vec::len),
        content_created: image.get("contentCreated").and_then(date),
        resolution: text(&image, "resolution"),
        colour_space: text(&image, "colourSpace"),
        colour_profile: text(&image, "colourProfile"),
        frontmatter,
        frontmatter_warning: text(data, "frontmatterWarning"),
        table: (kind == FileKind::Database)
            .then(|| table_of(data).ok())
            .flatten(),
    })
}

/// Seconds since the epoch of an ISO 8601 date (`2026-12-21T10:00:00Z`), to the second; `None` for anything else.
fn parse_date(text: &str) -> Option<f64> {
    let (date, time) = text.split_once('T')?;
    let mut parts = date.split('-');
    let (year, month, day): (i64, i64, i64) = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    let clock = time.trim_end_matches('Z');
    let clock = clock.split(['+', '.']).next().unwrap_or(clock);
    let mut parts = clock.split(':');
    let (hour, minute, second): (i64, i64, i64) = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts
            .next()
            .and_then(|second| second.parse().ok())
            .unwrap_or(0),
    );
    // Days since 1970-01-01 of a proleptic Gregorian date.
    let (year, month) = if month <= 2 {
        (year - 1, month + 12)
    } else {
        (year, month)
    };
    let days = 365 * year + year / 4 - year / 100 + year / 400 + (153 * (month - 3) + 2) / 5 + day
        - 719_469
        - 1
        + 1;
    Some(((days * 24 + hour) * 60 + minute) as f64 * 60.0 + second as f64)
}

/// The bytes of a `data:image/png;base64,...` URL.
pub fn image_bytes(url: &str) -> Option<Vec<u8>> {
    let (_, payload) = url.split_once(";base64,")?;
    base64::engine::general_purpose::STANDARD
        .decode(payload)
        .ok()
}

/// A size as "812 B", "4.5 KiB" or "1.2 MiB".
pub fn file_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_info_answer_gives_the_details_and_an_error_answer_the_reason() {
        let data = json!({
            "kind": "pdf",
            "file": {"type": "PDF document", "sizeBytes": 2048, "modified": 1_700_000_000},
            "pages": [{"width": 595, "height": 842}, {"width": 595, "height": 842}],
        });
        let details = details_of(&data).expect("details");
        assert_eq!(details.kind, FileKind::Pdf);
        assert_eq!(details.pages.len(), 2);
        assert_eq!(details.size_bytes, 2048);
        assert_eq!(
            details_of(&json!({"error": "Too big"})),
            Err("Too big".to_owned())
        );
    }

    #[test]
    fn sizes_read_in_bytes_kibibytes_and_mebibytes() {
        assert_eq!(file_size(812), "812 B");
        assert_eq!(file_size(4608), "4.5 KiB");
        assert_eq!(file_size(1_258_291), "1.2 MiB");
    }

    #[test]
    fn dates_are_read_to_the_second() {
        assert_eq!(parse_date("1970-01-02T00:00:01Z"), Some(86_401.0));
        assert_eq!(parse_date("2000-03-01T00:00:00Z"), Some(951_868_800.0));
        assert_eq!(parse_date("nonsense"), None);
    }

    #[test]
    fn a_page_url_is_decoded() {
        assert_eq!(
            image_bytes("data:image/png;base64,aGk="),
            Some(b"hi".to_vec())
        );
        assert_eq!(image_bytes("nonsense"), None);
    }

    #[test]
    fn the_helper_is_an_executable_or_python_with_its_directory() {
        // SAFETY of the environment is the test runner's: this test reads, it does not set.
        if std::env::var("BINGUX_PREVIEW_HELPER").is_err() {
            let command = helper_command(Some("/opt/helpers")).expect("a command");
            assert_eq!(command.last().map(String::as_str), Some("serve"));
            assert!(
                command
                    .iter()
                    .any(|part| part.ends_with("/preview-document.py"))
            );
        }
    }
}
