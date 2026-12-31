//! The persistent preview worker: a cache and cancellable foreground and background jobs behind a line protocol.
//!
//! Lines of JSON come in on standard input and go out on standard output:
//!
//! ```text
//! in   {"op":"request","id":N,"args":["info", PATH]}      also ["page", PATH, INDEX, WIDTH] and ["table", PATH, NAME, OFFSET]
//! in   {"op":"cancel","id":N}
//! in   {"op":"preload","paths":[PATH, ...]}               the files likely to be asked for next (the first six count)
//! out  {"ready":true}
//! out  {"id":N,"data":{...}}                              the answer, or {"error": "..."}
//! out  {"preloaded":PATH}
//! ```
//!
//! Every request runs as a process of this binary (`preview-document info|page|table ...`) with a 28 second limit, at most two at
//! a time. A file that nobody waits for any more is not prepared: its process is stopped. While no request is open, the preloaded
//! files are prepared one at a time, at a lower priority, and their first pages are kept for the request that follows.
//!
//! One thread owns all the state and every line written; the processes run on threads of their own and report back by events.

use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, Write};
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::limits::check_file;
use super::{Failure, Outcome};

const CACHE_BYTES: usize = 64 * 1024 * 1024;
const WARM_WIDTH: i64 = 1024;
const RUN_LIMIT: Duration = Duration::from_secs(28);
const FOREGROUND: usize = 2;
const WARMED_KEPT: usize = 64;
const PRELOAD_FILES: usize = 6;

static TERMINATED: AtomicBool = AtomicBool::new(false);
static ACTIVE_RUNS: AtomicUsize = AtomicUsize::new(0);

extern "C" fn on_terminate(_: libc::c_int) {
    TERMINATED.store(true, Ordering::SeqCst);
}

/// What identifies a file as it is now: a changed file is a new file to the cache.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Stamp {
    filename: String,
    device: u64,
    inode: u64,
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
    /// An SQLite file's write-ahead log counts as part of it.
    log: Option<(u64, i64, i64)>,
}

fn identity(filename: &str) -> Outcome<Stamp> {
    let path = std::path::Path::new(filename);
    let stat = check_file(path)?;
    let log = std::fs::metadata(format!("{filename}-wal"))
        .ok()
        .filter(std::fs::Metadata::is_file)
        .map(|stat| (stat.len(), stat.mtime(), stat.mtime_nsec()));
    Ok(Stamp {
        filename: filename.to_owned(),
        device: stat.dev(),
        inode: stat.ino(),
        size: stat.len(),
        modified: (stat.mtime(), stat.mtime_nsec()),
        changed: (stat.ctime(), stat.ctime_nsec()),
        log,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Argument {
    Number(i64),
    Text(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    stamp: Stamp,
    mode: String,
    options: Vec<Argument>,
}

fn text_of(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn request_key(arguments: &[Value]) -> Outcome<Key> {
    let unknown = || Failure::new("Unknown preview request.");
    let [mode, filename, options @ ..] = arguments else {
        return Err(unknown());
    };
    let (mode, filename) = (
        text_of(mode).ok_or_else(unknown)?,
        text_of(filename).ok_or_else(unknown)?,
    );
    if !matches!(mode.as_str(), "info" | "page" | "table") {
        return Err(unknown());
    }
    let options: Vec<Argument> = if mode == "page" {
        let number = |index: usize| -> Outcome<i64> {
            options
                .get(index)
                .and_then(text_of)
                .and_then(|text| text.trim().parse().ok())
                .ok_or_else(unknown)
        };
        let width = number(1)?;
        vec![
            Argument::Number(number(0)?),
            Argument::Number(((width + 127).div_euclid(128) * 128).clamp(128, 2400)),
        ]
    } else {
        options
            .iter()
            .filter_map(text_of)
            .map(Argument::Text)
            .collect()
    };
    Ok(Key {
        stamp: identity(&filename)?,
        mode,
        options,
    })
}

/// Answers by key, the least recently used first out; a page may be answered by a wider one of the same file.
#[derive(Default)]
struct Cache {
    entries: Vec<(Key, Value, usize)>,
    bytes: usize,
}

impl Cache {
    fn get(&mut self, key: &Key) -> Option<Value> {
        let exact = self.entries.iter().position(|(other, ..)| other == key);
        let index = exact.or_else(|| {
            if key.mode != "page" {
                return None;
            }
            let (Some(Argument::Number(page)), Some(Argument::Number(width))) =
                (key.options.first(), key.options.get(1))
            else {
                return None;
            };
            self.entries
                .iter()
                .enumerate()
                .filter_map(|(index, (other, ..))| {
                    match (other.options.first(), other.options.get(1)) {
                        (
                            Some(Argument::Number(other_page)),
                            Some(Argument::Number(other_width)),
                        ) if other.stamp == key.stamp
                            && other.mode == key.mode
                            && other_page == page
                            && other_width >= width =>
                        {
                            Some((index, *other_width))
                        }
                        _ => None,
                    }
                })
                .min_by_key(|&(_, other_width)| other_width)
                .map(|(index, _)| index)
        })?;
        let entry = self.entries.remove(index);
        let value = entry.1.clone();
        self.entries.push(entry);
        Some(value)
    }

    fn put(&mut self, key: &Key, value: &Value) {
        if value.get("error").is_some() {
            return;
        }
        let size = value.to_string().len();
        if size > CACHE_BYTES {
            return;
        }
        if let Some(index) = self.entries.iter().position(|(other, ..)| other == key) {
            self.bytes -= self.entries.remove(index).2;
        }
        while !self.entries.is_empty() && self.bytes + size > CACHE_BYTES {
            self.bytes -= self.entries.remove(0).2;
        }
        self.entries.push((key.clone(), value.clone(), size));
        self.bytes += size;
    }
}

/// How a process of this binary ended.
enum Run {
    Done(Value),
    Cancelled,
    Failed(String),
}

fn terminate(child: &mut std::process::Child) {
    // SAFETY: the pid is that of a child this thread has not yet waited for.
    unsafe { libc::kill(i32::try_from(child.id()).unwrap_or(0), libc::SIGTERM) };
    let deadline = Instant::now() + Duration::from_secs(1);
    while Instant::now() < deadline {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn run_child(arguments: &[String], background: bool, cancel: &AtomicBool) -> Run {
    let Ok(program) = std::env::current_exe() else {
        return Run::Failed("The preview program could not be found.".to_owned());
    };
    let mut command = Command::new(program);
    command
        .arg("preview-document")
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if background {
        // SAFETY: nice is async-signal-safe and the closure touches nothing else.
        unsafe {
            command.pre_exec(|| {
                libc::nice(10);
                Ok(())
            });
        }
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => return Run::Failed(error.to_string()),
    };
    let mut stream = child.stdout.take();
    let reader = thread::spawn(move || {
        let mut output = Vec::new();
        if let Some(stream) = stream.as_mut() {
            let _ = std::io::Read::read_to_end(stream, &mut output);
        }
        output
    });
    let deadline = Instant::now() + RUN_LIMIT;
    loop {
        if cancel.load(Ordering::SeqCst) {
            terminate(&mut child);
            return Run::Cancelled;
        }
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() >= deadline => {
                terminate(&mut child);
                return Run::Done(
                    json!({"error": "This file took too long to prepare for preview."}),
                );
            }
            Ok(None) => thread::sleep(Duration::from_millis(20)),
            Err(error) => return Run::Failed(error.to_string()),
        }
    }
    let output = reader.join().unwrap_or_default();
    serde_json::from_slice(&output).map_or_else(
        |_| Run::Failed("The preview process ended without an answer.".to_owned()),
        Run::Done,
    )
}

enum Event {
    Line(String),
    Closed,
    Fetched {
        job: u64,
        run: Run,
    },
    Warmed {
        filename: String,
        stamp: Stamp,
        run: Run,
    },
}

#[derive(PartialEq, Eq)]
enum Stage {
    /// Waiting for the preparation of the same file that runs in the background.
    JoiningWarm,
    Queued,
    Running,
}

struct Job {
    key: Key,
    stage: Stage,
    cancel: Arc<AtomicBool>,
}

struct Warm {
    filename: String,
    cancel: Arc<AtomicBool>,
}

struct Service {
    events: mpsc::Sender<Event>,
    cache: Cache,
    requests: BTreeMap<String, (Value, Key)>,
    jobs: BTreeMap<u64, Job>,
    next_job: u64,
    queue: VecDeque<u64>,
    running: usize,
    warm: Option<Warm>,
    warm_paths: Vec<String>,
    warmed: Vec<(Stamp, bool)>,
    closed: bool,
}

impl Service {
    fn emit(&self, record: &Value) {
        let mut out = std::io::stdout().lock();
        if writeln!(out, "{record}")
            .and_then(|()| out.flush())
            .is_err()
        {
            // The reader went away: there is nobody left to tell.
            std::process::exit(0);
        }
    }

    fn spawn_run(
        &self,
        arguments: Vec<String>,
        background: bool,
        cancel: Arc<AtomicBool>,
        report: impl FnOnce(Run) -> Event + Send + 'static,
    ) {
        let events = self.events.clone();
        ACTIVE_RUNS.fetch_add(1, Ordering::SeqCst);
        thread::spawn(move || {
            let run = run_child(&arguments, background, &cancel);
            let _ = events.send(report(run));
            ACTIVE_RUNS.fetch_sub(1, Ordering::SeqCst);
        });
    }

    fn handle(&mut self, line: &str) {
        let Ok(request) = serde_json::from_str::<Value>(line) else {
            return;
        };
        match request.get("op").and_then(Value::as_str) {
            Some("preload") => {
                let paths = request
                    .get("paths")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                self.preload(paths);
            }
            Some("cancel") => {
                if let Some(id) = request.get("id") {
                    if self.requests.remove(&id.to_string()).is_some() {
                        self.settle();
                    }
                }
            }
            Some("request") => {
                if let (Some(id), Some(arguments)) = (
                    request.get("id"),
                    request.get("args").and_then(Value::as_array),
                ) {
                    self.request(id.clone(), arguments);
                }
            }
            _ => {}
        }
    }

    fn request(&mut self, id: Value, arguments: &[Value]) {
        let key = match request_key(arguments) {
            Ok(key) => key,
            Err(error) => {
                self.emit(&json!({"id": id, "data": {"error": error.0}}));
                self.settle();
                return;
            }
        };
        if let Some(result) = self.cache.get(&key) {
            self.emit(&json!({"id": id, "data": result}));
            self.settle();
            return;
        }
        let existing = self
            .jobs
            .iter()
            .find(|(_, job)| job.key == key)
            .map(|(number, _)| *number);
        self.requests.insert(id.to_string(), (id, key.clone()));
        if existing.is_none() {
            self.begin(key);
        }
    }

    /// Starts the preparation of `key`: after the background preparation of the same file, beside one of another file (which is
    /// stopped), or at once.
    fn begin(&mut self, key: Key) {
        let number = self.next_job;
        self.next_job += 1;
        let filename = key.stamp.filename.clone();
        let mut job = Job {
            key,
            stage: Stage::Queued,
            cancel: Arc::new(AtomicBool::new(false)),
        };
        match &self.warm {
            Some(warm) if warm.filename == filename => job.stage = Stage::JoiningWarm,
            Some(warm) => warm.cancel.store(true, Ordering::SeqCst),
            None => {}
        }
        let queued = job.stage == Stage::Queued;
        self.jobs.insert(number, job);
        if queued {
            self.queue.push_back(number);
            self.pump();
        }
    }

    fn pump(&mut self) {
        while self.running < FOREGROUND {
            let Some(number) = self.queue.pop_front() else {
                return;
            };
            let Some(job) = self.jobs.get_mut(&number) else {
                continue;
            };
            job.stage = Stage::Running;
            self.running += 1;
            let mut arguments = vec![job.key.mode.clone(), job.key.stamp.filename.clone()];
            arguments.extend(job.key.options.iter().map(|option| match option {
                Argument::Number(number) => number.to_string(),
                Argument::Text(text) => text.clone(),
            }));
            let cancel = Arc::clone(&job.cancel);
            self.spawn_run(arguments, false, cancel, move |run| Event::Fetched {
                job: number,
                run,
            });
        }
    }

    fn fetched(&mut self, number: u64, run: Run) {
        self.running = self.running.saturating_sub(1);
        self.pump();
        let Some(job) = self.jobs.remove(&number) else {
            return;
        };
        let result = match run {
            Run::Cancelled => return,
            Run::Failed(message) => json!({"error": message}),
            Run::Done(value) => match identity(&job.key.stamp.filename) {
                Ok(stamp) if stamp == job.key.stamp => {
                    self.cache.put(&job.key, &value);
                    value
                }
                Ok(_) => {
                    json!({"error": "The file changed while its preview was loading. Select it again."})
                }
                Err(error) => json!({"error": error.0}),
            },
        };
        self.answer(&job.key, &result);
    }

    /// Gives every request for `key` the result, then looks for work that nobody waits for.
    fn answer(&mut self, key: &Key, result: &Value) {
        let waiting: Vec<String> = self
            .requests
            .iter()
            .filter(|(_, (_, wanted))| wanted == key)
            .map(|(id, _)| id.clone())
            .collect();
        for id in waiting {
            if let Some((id, _)) = self.requests.remove(&id) {
                self.emit(&json!({"id": id, "data": result}));
            }
        }
        self.settle();
    }

    /// Stops the jobs no request waits for any more, then prepares the next preloaded file when the service is idle.
    fn settle(&mut self) {
        let wanted: Vec<Key> = self.requests.values().map(|(_, key)| key.clone()).collect();
        let unwanted: Vec<u64> = self
            .jobs
            .iter()
            .filter(|(_, job)| !wanted.contains(&job.key))
            .map(|(number, _)| *number)
            .collect();
        for number in unwanted {
            if let Some(job) = self.jobs.remove(&number) {
                job.cancel.store(true, Ordering::SeqCst);
            }
            self.queue.retain(|queued| *queued != number);
        }
        self.start_warming();
    }

    fn preload(&mut self, paths: &[Value]) {
        let mut chosen: Vec<String> = Vec::new();
        for path in paths
            .iter()
            .filter_map(Value::as_str)
            .filter(|path| path.starts_with('/'))
        {
            if !chosen.iter().any(|known| known == path) {
                chosen.push(path.to_owned());
            }
        }
        chosen.truncate(PRELOAD_FILES);
        self.warm_paths = chosen;
        // Revisit evicted entries only when navigation changes the preload plan; continuously trying to fit every candidate would
        // thrash a full cache.
        let Self {
            warmed,
            warm_paths,
            cache,
            ..
        } = self;
        warmed.retain(|(stamp, successful)| {
            let info = Key {
                stamp: stamp.clone(),
                mode: "info".to_owned(),
                options: Vec::new(),
            };
            !(*successful && warm_paths.contains(&stamp.filename) && cache.get(&info).is_none())
        });
        if let Some(warm) = &self.warm
            && !self.warm_paths.contains(&warm.filename)
            // A visible request that joined this job still needs its result.
            && !self.requests.values().any(|(_, key)| key.stamp.filename == warm.filename)
        {
            warm.cancel.store(true, Ordering::SeqCst);
        }
        self.start_warming();
    }

    fn start_warming(&mut self) {
        if self.closed || !self.requests.is_empty() || self.warm.is_some() {
            return;
        }
        for filename in self.warm_paths.clone() {
            let Ok(stamp) = identity(&filename) else {
                continue;
            };
            if self.warmed.iter().any(|(known, _)| *known == stamp) {
                continue;
            }
            let cancel = Arc::new(AtomicBool::new(false));
            self.warm = Some(Warm {
                filename: filename.clone(),
                cancel: Arc::clone(&cancel),
            });
            let arguments = vec!["warm".to_owned(), filename.clone(), WARM_WIDTH.to_string()];
            self.spawn_run(arguments, true, cancel, move |run| Event::Warmed {
                filename,
                stamp,
                run,
            });
            break;
        }
    }

    fn warmed(&mut self, filename: &str, stamp: Stamp, run: Run) {
        self.warm = None;
        match run {
            Run::Cancelled => {}
            Run::Failed(_) => self.mark_warmed(stamp, false),
            Run::Done(result) => {
                if identity(filename).is_ok_and(|now| now == stamp) {
                    let info = result
                        .get("info")
                        .filter(|info| info.as_object().is_some_and(|map| !map.is_empty()));
                    if let Some(info) = info {
                        let key = |mode: &str, options: Vec<Argument>| Key {
                            stamp: stamp.clone(),
                            mode: mode.to_owned(),
                            options,
                        };
                        self.cache.put(&key("info", Vec::new()), info);
                        for (page, data) in result
                            .get("pages")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .enumerate()
                        {
                            self.cache.put(
                                &key(
                                    "page",
                                    vec![
                                        Argument::Number(page as i64),
                                        Argument::Number(WARM_WIDTH),
                                    ],
                                ),
                                data,
                            );
                        }
                        self.emit(&json!({"preloaded": filename}));
                    }
                    self.mark_warmed(stamp, info.is_some());
                }
            }
        }
        // Requests that joined this preparation take its result, or start their own.
        let joined: Vec<u64> = self
            .jobs
            .iter()
            .filter(|(_, job)| {
                job.stage == Stage::JoiningWarm && job.key.stamp.filename == filename
            })
            .map(|(number, _)| *number)
            .collect();
        for number in joined {
            let Some(key) = self.jobs.get(&number).map(|job| job.key.clone()) else {
                continue;
            };
            if let Some(result) = self.cache.get(&key) {
                self.jobs.remove(&number);
                self.answer(&key, &result);
            } else if let Some(job) = self.jobs.get_mut(&number) {
                job.stage = Stage::Queued;
                self.queue.push_back(number);
            }
        }
        self.pump();
        self.start_warming();
    }

    fn mark_warmed(&mut self, stamp: Stamp, successful: bool) {
        self.warmed.retain(|(known, _)| *known != stamp);
        self.warmed.push((stamp, successful));
        while self.warmed.len() > WARMED_KEPT {
            self.warmed.remove(0);
        }
    }

    fn close(&mut self) {
        self.closed = true;
        for job in self.jobs.values() {
            job.cancel.store(true, Ordering::SeqCst);
        }
        if let Some(warm) = &self.warm {
            warm.cancel.store(true, Ordering::SeqCst);
        }
        // The threads stop their processes within a few milliseconds of the flag.
        let deadline = Instant::now() + Duration::from_millis(1500);
        while ACTIVE_RUNS.load(Ordering::SeqCst) > 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Runs the worker until its input ends or it is told to stop.
pub fn serve() {
    // SAFETY: the handler only stores to an atomic.
    unsafe {
        libc::signal(
            libc::SIGTERM,
            on_terminate as extern "C" fn(libc::c_int) as libc::sighandler_t,
        );
        libc::signal(
            libc::SIGINT,
            on_terminate as extern "C" fn(libc::c_int) as libc::sighandler_t,
        );
    }
    let (sender, receiver) = mpsc::channel();
    let input = sender.clone();
    thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if input.send(Event::Line(line)).is_err() {
                return;
            }
        }
        let _ = input.send(Event::Closed);
    });
    let mut service = Service {
        events: sender,
        cache: Cache::default(),
        requests: BTreeMap::new(),
        jobs: BTreeMap::new(),
        next_job: 0,
        queue: VecDeque::new(),
        running: 0,
        warm: None,
        warm_paths: Vec::new(),
        warmed: Vec::new(),
        closed: false,
    };
    service.emit(&json!({"ready": true}));
    while !TERMINATED.load(Ordering::SeqCst) {
        match receiver.recv_timeout(Duration::from_millis(100)) {
            Ok(Event::Line(line)) => service.handle(&line),
            Ok(Event::Fetched { job, run }) => service.fetched(job, run),
            Ok(Event::Warmed {
                filename,
                stamp,
                run,
            }) => service.warmed(&filename, stamp, run),
            Ok(Event::Closed) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    service.close();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(name: &str) -> Stamp {
        Stamp {
            filename: name.to_owned(),
            device: 1,
            inode: 2,
            size: 3,
            modified: (4, 5),
            changed: (6, 7),
            log: None,
        }
    }

    fn page(name: &str, index: i64, width: i64) -> Key {
        Key {
            stamp: stamp(name),
            mode: "page".to_owned(),
            options: vec![Argument::Number(index), Argument::Number(width)],
        }
    }

    #[test]
    fn a_page_is_answered_by_the_narrowest_wider_one_of_the_same_file() {
        let mut cache = Cache::default();
        cache.put(&page("/a", 0, 2048), &json!({"image": "wide"}));
        cache.put(&page("/a", 0, 1024), &json!({"image": "medium"}));
        cache.put(&page("/a", 1, 2048), &json!({"image": "other page"}));
        cache.put(&page("/b", 0, 1024), &json!({"image": "other file"}));
        assert_eq!(
            cache.get(&page("/a", 0, 512)),
            Some(json!({"image": "medium"}))
        );
        assert_eq!(
            cache.get(&page("/a", 0, 1024)),
            Some(json!({"image": "medium"}))
        );
        assert_eq!(
            cache.get(&page("/a", 0, 1536)),
            Some(json!({"image": "wide"}))
        );
        assert_eq!(
            cache.get(&page("/a", 0, 2400)),
            None,
            "nothing wider than the request"
        );
        assert_eq!(cache.get(&page("/c", 0, 128)), None);
    }

    #[test]
    fn an_error_is_never_cached_and_the_oldest_entry_goes_first() {
        let mut cache = Cache::default();
        cache.put(&page("/a", 0, 128), &json!({"error": "no"}));
        assert!(cache.entries.is_empty());
        let big = json!({"image": "x".repeat(CACHE_BYTES / 2 + 1)});
        cache.put(&page("/a", 0, 128), &big);
        cache.put(&page("/b", 0, 128), &big);
        assert_eq!(cache.entries.len(), 1, "two halves of the limit do not fit");
        assert_eq!(cache.entries[0].0.stamp.filename, "/b");
        assert!(cache.bytes <= CACHE_BYTES);
    }

    #[test]
    fn a_request_names_a_known_mode_and_rounds_its_page_width_up() {
        let unknown =
            request_key(&[json!("explode"), json!("/nonexistent")]).expect_err("unknown mode");
        assert_eq!(unknown.0, "Unknown preview request.");
        let missing = request_key(&[json!("info"), json!("/nonexistent/file.txt")])
            .expect_err("missing file");
        assert_eq!(missing.0, "This file is no longer available.");
        let directory = tempfile::tempdir().expect("a directory");
        let path = directory.path().join("a.txt");
        std::fs::write(&path, "x").expect("file");
        let name = path.to_string_lossy().into_owned();
        let key =
            request_key(&[json!("page"), json!(name), json!(1), json!("700")]).expect("a key");
        assert_eq!(
            key.options,
            vec![Argument::Number(1), Argument::Number(768)]
        );
        let key =
            request_key(&[json!("page"), json!(name), json!("0"), json!(9000)]).expect("a key");
        assert_eq!(key.options[1], Argument::Number(2400));
        assert!(request_key(&[json!("page"), json!(name)]).is_err());
    }
}
