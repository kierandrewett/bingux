//! What the plugin thread waits on when a callback holds it too long.
//!
//! Every native plugin's callbacks run on one thread, and Gnoblin strikes a callback at 2 s of wall time. A callback that is
//! asleep (neither on a CPU nor in the run queue) leaves no trace in its own CPU time, and the `slow callback` line that names it
//! comes after the wait has ended. With `BINGUX_SHELL_TIMING=1` the host starts a watchdog thread that looks at the plugin thread
//! while the callback is still running. Once the callback has run for [`STALL_AFTER`] (or `BINGUX_SHELL_STALL_MS`) of wall time
//! the watchdog logs one `shell: stalled callback` line, and again every [`REPEAT`] while the callback goes on, at most
//! [`DUMPS`] times, with:
//!
//! - `state` and `wchan`: what the kernel says the thread is doing (`S`, `D`, `R`) and the kernel function it sleeps in;
//! - `syscall`: the system call it is inside, with its arguments, and the stack pointer and program counter at that point;
//! - `stack`: the return addresses found on its stack, newest first, as `module+0xfileoffset`;
//! - `others`: what every other thread of the process is doing, counted by name, state and `wchan`.
//!
//! The stack is read from `/proc/self/mem` and filtered to words that point just after a call instruction, so it needs no
//! signal and no unsafe code, and cannot disturb the thread it looks at. `tests/desktop/stall-stacks.py` turns the offsets into
//! function names with `addr2line`.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use gnoblin::{Host, LogLevel, Poster};

use crate::worker::{Stop, Worker};

/// How long a callback runs before the watchdog first looks at the thread.
pub const STALL_AFTER: Duration = Duration::from_millis(250);

/// How long a callback that goes on is left before the watchdog looks again.
pub const REPEAT: Duration = Duration::from_millis(500);

/// How many times the watchdog looks at one callback.
pub const DUMPS: u32 = 4;

/// How often the watchdog looks at the plugin thread's state while a callback runs, to count the time it spends asleep by the
/// kernel function it sleeps in (`slept_in` on the `slow callback` line).
pub const SAMPLE: Duration = Duration::from_millis(2);

/// How long the plugin thread must sleep without a break inside one callback before the watchdog takes a stack of it: a sleep that
/// ends before the callback's own look ([`STALL_AFTER`]) would otherwise leave no trace of what it waited on.
pub const SLEEP_LOOK: Duration = Duration::from_millis(8);

/// How many sleeps of one callback get a stack.
const SLEEP_DUMPS: u32 = 8;

/// How much of the stack above the stack pointer is read: the live frames of a thread blocked in a callback are well within it.
const STACK_BYTES: usize = 96 * 1024;

/// How many frames a line carries at most.
const FRAMES: usize = 48;

/// Reads `BINGUX_SHELL_TIMING` (`1`, `true`, `all` or `watch`, which starts the watchdog without logging every turn) and
/// `BINGUX_SHELL_STALL_MS`: how long a callback runs before it is looked at, or `None` when the watchdog is off.
pub fn limit_from_env() -> Option<Duration> {
    limit_of(
        std::env::var("BINGUX_SHELL_TIMING").ok().as_deref(),
        std::env::var("BINGUX_SHELL_STALL_MS").ok().as_deref(),
    )
}

fn limit_of(timing: Option<&str>, stall_ms: Option<&str>) -> Option<Duration> {
    if !matches!(timing, Some("1" | "true" | "all" | "watch")) {
        return None;
    }
    let asked = stall_ms
        .and_then(|text| text.parse::<u64>().ok())
        .filter(|ms| *ms > 0)
        .map(Duration::from_millis);
    Some(asked.unwrap_or(STALL_AFTER))
}

/// What the plugin thread tells the watchdog, and the watchdog reads.
#[derive(Debug)]
pub struct Gauge {
    origin: Instant,
    /// When the outermost running callback began, in nanoseconds after `origin`, plus one; zero when none runs.
    since: AtomicU64,
    /// How many callbacks are running inside one another.
    depth: AtomicU32,
    /// What the watchdog saw the thread asleep in, for the callback it names.
    slept: Mutex<Slept>,
}

/// What the watchdog saw of one callback: the samples that found the plugin thread asleep, and how often it looked at all.
#[derive(Debug, Default)]
struct Slept {
    /// The callback's mark ([`Gauge::running`]).
    mark: u64,
    /// `state:kernel function` and how many samples found the thread there.
    counts: BTreeMap<String, u32>,
    /// How many times the watchdog looked at the thread.
    ticks: u32,
    /// How long the callback had run at the last look.
    last_look: Duration,
    /// The longest the watchdog went without looking (the callback's start counts as a look): a machine that starves the watchdog
    /// starves the plugin thread too, and a sleep inside such a gap leaves no sample.
    widest_gap: Duration,
}

impl Slept {
    /// Forgets the last callback's samples when `mark` is another one.
    fn of(&mut self, mark: u64) {
        if self.mark != mark {
            *self = Self {
                mark,
                ..Self::default()
            };
        }
    }
}

impl Gauge {
    fn new() -> Self {
        Self {
            origin: Instant::now(),
            since: AtomicU64::new(0),
            depth: AtomicU32::new(0),
            slept: Mutex::new(Slept::default()),
        }
    }

    /// The watchdog looked at the thread of callback `mark`, which has run for `held`.
    fn note_look(&self, mark: u64, held: Duration) {
        let mut slept = self.slept.lock().unwrap_or_else(PoisonError::into_inner);
        slept.of(mark);
        slept.ticks += 1;
        let gap = held.saturating_sub(slept.last_look);
        slept.widest_gap = slept.widest_gap.max(gap);
        slept.last_look = held;
    }

    /// The watchdog found the thread of callback `mark` asleep in `what`.
    fn note_sleep(&self, mark: u64, what: &str) {
        let mut slept = self.slept.lock().unwrap_or_else(PoisonError::into_inner);
        slept.of(mark);
        *slept.counts.entry(what.to_owned()).or_default() += 1;
    }

    /// What the watchdog saw of the running callback, for its `slow callback` line: ` slept_in=[what=N ...] sample_ms=N` (the samples
    /// that found the thread asleep, most first; left out when there were none) and ` watch_looks=N watch_gap_ms=N` (how many
    /// looks it made and the longest wait between two: a callback of 300 ms with 150 looks and none asleep was not asleep, one with
    /// 3 looks has gaps nothing can be said about). Empty when no callback runs or the watchdog has not looked yet.
    fn slept_in(&self) -> String {
        let Some((mark, held)) = self.running() else {
            return String::new();
        };
        let slept = self.slept.lock().unwrap_or_else(PoisonError::into_inner);
        if slept.mark != mark || slept.ticks == 0 {
            return String::new();
        }
        let mut text = String::new();
        if !slept.counts.is_empty() {
            let mut counted: Vec<(&String, &u32)> = slept.counts.iter().collect();
            counted.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
            let list: Vec<String> = counted
                .into_iter()
                .map(|(what, count)| format!("{what}={count}"))
                .collect();
            text = format!(
                " slept_in=[{}] sample_ms={}",
                list.join(" "),
                SAMPLE.as_millis()
            );
        }
        // The stretch since the last look is a gap too: the callback ends inside it.
        let widest = slept.widest_gap.max(held.saturating_sub(slept.last_look));
        text.push_str(&format!(
            " watch_looks={} watch_gap_ms={}",
            slept.ticks,
            widest.as_millis()
        ));
        text
    }

    /// A callback begins on the plugin thread: the watchdog times it until the returned guard is dropped. Callbacks inside one
    /// that is running belong to it.
    pub fn arm(self: &Arc<Self>) -> Armed {
        if self.depth.fetch_add(1, Ordering::AcqRel) == 0 {
            let at = u64::try_from(self.origin.elapsed().as_nanos()).unwrap_or(u64::MAX - 1);
            self.since.store(at + 1, Ordering::Release);
        }
        Armed(Some(Arc::clone(self)))
    }

    /// How long the running callback has run, with the mark that tells it from the next one.
    fn running(&self) -> Option<(u64, Duration)> {
        let since = self.since.load(Ordering::Acquire);
        if since == 0 {
            return None;
        }
        let began = Duration::from_nanos(since - 1);
        Some((since, self.origin.elapsed().saturating_sub(began)))
    }
}

/// A callback that is being timed; the watchdog stops timing it when this is dropped.
#[derive(Debug)]
pub struct Armed(Option<Arc<Gauge>>);

impl Drop for Armed {
    fn drop(&mut self) {
        if let Some(gauge) = self.0.take()
            && gauge.depth.fetch_sub(1, Ordering::AcqRel) == 1
        {
            gauge.since.store(0, Ordering::Release);
        }
    }
}

impl Armed {
    /// A guard that times nothing, for a plugin that runs without the watchdog.
    pub const fn idle() -> Self {
        Self(None)
    }
}

thread_local! {
    /// The gauge of this plugin's watchdog; every plugin library has its own copy of this module, so this is the plugin's.
    static CURRENT: RefCell<Option<Arc<Gauge>>> = const { RefCell::new(None) };
}

/// What the watchdog saw of the plugin thread during the callback that is running, for the `slow callback` line: a
/// ` slept_in=[state:function=N ...]` field (most samples first, one sample every [`SAMPLE`]; left out when no sample found the
/// thread asleep) and ` watch_looks=N watch_gap_ms=N` (how many looks the watchdog made and the longest it went without one), or
/// nothing when the watchdog is off. A sleep of a few samples is a wait the thread took on something (a lock, a file, a page); none
/// with a long `asleep` time and many looks is time the machine took, and with few looks or a wide gap the watchdog itself was
/// kept off a CPU and the samples say nothing.
pub fn slept_in() -> String {
    CURRENT.with(|current| {
        current
            .borrow()
            .as_ref()
            .map(|gauge| gauge.slept_in())
            .unwrap_or_default()
    })
}

/// Keeps `gauge` as the one [`arm`] times callbacks with.
pub fn install(gauge: Arc<Gauge>) {
    CURRENT.with(|current| *current.borrow_mut() = Some(gauge));
}

/// Forgets the gauge, when the plugin's generation retires.
pub fn remove() {
    CURRENT.with(|current| current.borrow_mut().take());
}

/// A callback of the plugin begins on the plugin thread: the watchdog, when there is one, times it until the guard is dropped.
pub fn arm() -> Armed {
    CURRENT.with(|current| {
        current
            .borrow()
            .as_ref()
            .map_or_else(Armed::idle, Gauge::arm)
    })
}

/// Starts the watchdog for the calling thread, the plugin thread, when `BINGUX_SHELL_TIMING` asks for it. The gauge is what the
/// plugin thread arms; the worker is told to stop with the generation.
pub fn start(host: &Host) -> Option<(Arc<Gauge>, Worker)> {
    let limit = limit_from_env()?;
    let task = std::fs::read_link("/proc/thread-self")
        .ok()?
        .to_str()?
        .rsplit('/')
        .next()?
        .to_owned();
    let gauge = Arc::new(Gauge::new());
    let seen = Arc::clone(&gauge);
    let poster = host.poster();
    let worker = Worker::spawn(
        "bingux-stall",
        || {},
        move |stop| look_while_running(&seen, &poster, &task, limit, stop),
    )
    .ok()?;
    Some((gauge, worker))
}

/// What the watchdog has done about the callback it last looked at, between two of its ticks.
#[derive(Debug, Default)]
struct Watch {
    /// The callback last looked at (its mark) and how many looks it has had.
    looked_at: (u64, u32),
    /// How many samples in a row found the thread asleep.
    streak: u32,
    /// Whether the sleep the streak counts has a stack already.
    streak_dumped: bool,
    /// The callback that last got a stack of a sleep and how many it has had.
    slept_at: (u64, u32),
}

impl Watch {
    /// One tick: the lines to log. Every tick of a running callback counts a sleep by the kernel function the thread sleeps in
    /// ([`Gauge::slept_in`]); a sleep that has lasted [`SLEEP_LOOK`] gets a stack, and a callback that has run `limit` gets the look
    /// of [`Dump`] and again every [`REPEAT`].
    fn tick(&mut self, gauge: &Gauge, task: &str, limit: Duration) -> Vec<String> {
        let mut lines = Vec::new();
        let Some((mark, held)) = gauge.running() else {
            self.streak = 0;
            self.streak_dumped = false;
            return lines;
        };
        gauge.note_look(mark, held);
        if let Some(asleep) = asleep_in(task) {
            gauge.note_sleep(mark, &asleep);
            self.streak += 1;
            let (last_mark, dumps) = self.slept_at;
            let dumps = if last_mark == mark { dumps } else { 0 };
            if SAMPLE * self.streak >= SLEEP_LOOK && !self.streak_dumped && dumps < SLEEP_DUMPS {
                self.streak_dumped = true;
                self.slept_at = (mark, dumps + 1);
                lines.push(Dump::take(task).sleep_line(held, SAMPLE * self.streak));
            }
        } else {
            self.streak = 0;
            self.streak_dumped = false;
        }
        let (last_mark, looks) = self.looked_at;
        let looks = if last_mark == mark { looks } else { 0 };
        if looks < DUMPS && held >= limit + REPEAT * looks {
            self.looked_at = (mark, looks + 1);
            lines.push(Dump::take(task).line(held, looks + 1));
        }
        lines
    }
}

/// What the thread sleeps in, as `state:kernel function` (`S:futex_do_wait`, `D:lock_mm_and_find_vma`), when it is asleep and not
/// on a CPU or in the run queue.
fn asleep_in(task: &str) -> Option<String> {
    let base = format!("/proc/self/task/{task}");
    let state = state_of(&std::fs::read_to_string(format!("{base}/stat")).ok()?)?;
    if !matches!(state, 'S' | 'D') {
        return None;
    }
    let wchan = std::fs::read_to_string(format!("{base}/wchan")).unwrap_or_default();
    let wchan = if wchan.is_empty() || wchan == "0" {
        "-"
    } else {
        wchan.as_str()
    };
    Some(format!("{state}:{wchan}"))
}

fn look_while_running(gauge: &Gauge, poster: &Poster, task: &str, limit: Duration, stop: &Stop) {
    let mut watch = Watch::default();
    while !stop.sleep(SAMPLE) {
        for line in watch.tick(gauge, task, limit) {
            poster.log_at(LogLevel::Warn, &line);
        }
    }
}

/// What one look at the plugin thread found.
#[derive(Debug, Default)]
struct Dump {
    state: String,
    wchan: String,
    syscall: String,
    frames: Vec<String>,
    others: String,
    /// The threads other than the plugin thread that are in uninterruptible sleep (a read from the disk, a page fault waiting for
    /// a lock of the address space), each with its kernel function and the return addresses on its stack: what holds a lock the
    /// plugin thread waits for is often one of them.
    blocked: String,
}

impl Dump {
    fn take(task: &str) -> Self {
        let base = format!("/proc/self/task/{task}");
        let state = std::fs::read_to_string(format!("{base}/stat"))
            .ok()
            .and_then(|text| state_of(&text))
            .unwrap_or('?');
        let wchan = std::fs::read_to_string(format!("{base}/wchan")).unwrap_or_default();
        let raw = std::fs::read_to_string(format!("{base}/syscall")).unwrap_or_default();
        let call = Syscall::parse(&raw);
        let maps = std::fs::read_to_string("/proc/self/maps")
            .map(|text| mappings(&text))
            .unwrap_or_default();
        let frames = match &call {
            Some(call) => stack(&maps, call.sp).unwrap_or_default(),
            None => Vec::new(),
        };
        Self {
            state: state.to_string(),
            wchan: if wchan.is_empty() || wchan == "0" {
                "-".to_owned()
            } else {
                wchan
            },
            syscall: call.map_or_else(|| "?".to_owned(), |call| call.words(&maps)),
            frames,
            others: others(task),
            blocked: blocked_threads(task, &maps),
        }
    }

    fn line(&self, held: Duration, look: u32) -> String {
        format!(
            "shell: stalled callback (still running after {} ms; look {look} of {DUMPS}): state={} wchan={} syscall={} stack=[{}] others=[{}] blocked=[{}]",
            held.as_millis(),
            self.state,
            self.wchan,
            self.syscall,
            self.frames.join(" "),
            self.others,
            self.blocked,
        )
    }

    /// The line for a sleep inside a callback: the thread has been asleep for `slept` (as far as the samples tell) and the callback
    /// has run for `held`.
    fn sleep_line(&self, held: Duration, slept: Duration) -> String {
        format!(
            "shell: slept in callback (asleep for at least {} ms; the callback has run {} ms): state={} wchan={} syscall={} stack=[{}] others=[{}] blocked=[{}]",
            slept.as_millis(),
            held.as_millis(),
            self.state,
            self.wchan,
            self.syscall,
            self.frames.join(" "),
            self.others,
            self.blocked,
        )
    }
}

/// The state letter of a `/proc/<pid>/task/<tid>/stat` text: the first field after the command's closing parenthesis.
fn state_of(stat: &str) -> Option<char> {
    stat.rsplit_once(')')?.1.trim_start().chars().next()
}

/// A thread blocked in, or running in, a system call as `/proc/<pid>/task/<tid>/syscall` says.
#[derive(Debug, PartialEq, Eq)]
struct Syscall {
    /// The call's number, or none when the thread is in user code.
    number: Option<u64>,
    arguments: Vec<u64>,
    sp: u64,
    pc: u64,
}

impl Syscall {
    /// Reads `-1 sp pc` (not in a call) or `nr a0..a5 sp pc`; `running` and anything else give `None`.
    fn parse(text: &str) -> Option<Self> {
        let fields: Vec<&str> = text.split_whitespace().collect();
        let number = match fields.first()? {
            &"-1" => None,
            first => Some(first.parse::<u64>().ok()?),
        };
        let wanted = if number.is_some() { 9 } else { 3 };
        if fields.len() != wanted {
            return None;
        }
        let hex = |field: &str| u64::from_str_radix(field.trim_start_matches("0x"), 16).ok();
        let tail = &fields[fields.len() - 2..];
        let arguments = if number.is_some() {
            fields[1..7]
                .iter()
                .copied()
                .map(hex)
                .collect::<Option<Vec<_>>>()?
        } else {
            Vec::new()
        };
        Some(Self {
            number,
            arguments,
            sp: hex(tail[0])?,
            pc: hex(tail[1])?,
        })
    }

    /// The call in words; `pc` is where the thread was, as a place in a module when the mappings know it.
    fn words(&self, maps: &[Mapping]) -> String {
        let pc = locate(maps, self.pc).unwrap_or_else(|| format!("{:#x}", self.pc));
        let Some(number) = self.number else {
            return format!("none sp={:#x} pc={pc}", self.sp);
        };
        let arguments: Vec<String> = self
            .arguments
            .iter()
            .map(|argument| format!("{argument:#x}"))
            .collect();
        format!(
            "{}({}) args=[{}] sp={:#x} pc={pc}",
            name_of(number),
            number,
            arguments.join(","),
            self.sp
        )
    }
}

/// The name of a system call by its x86-64 number, for the ones a blocked callback is likely to be in.
fn name_of(number: u64) -> &'static str {
    if cfg!(not(target_arch = "x86_64")) {
        return "syscall";
    }
    match number {
        0 => "read",
        1 => "write",
        3 => "close",
        5 => "fstat",
        7 => "poll",
        9 => "mmap",
        10 => "mprotect",
        11 => "munmap",
        12 => "brk",
        17 => "pread64",
        20 => "writev",
        35 => "nanosleep",
        44 => "sendto",
        45 => "recvfrom",
        46 => "sendmsg",
        47 => "recvmsg",
        56 => "clone",
        59 => "execve",
        61 => "wait4",
        74 => "fsync",
        202 => "futex",
        228 => "clock_gettime",
        230 => "clock_nanosleep",
        232 => "epoll_wait",
        257 => "openat",
        262 => "newfstatat",
        271 => "ppoll",
        281 => "epoll_pwait",
        290 => "eventfd2",
        435 => "clone3",
        _ => "syscall",
    }
}

/// One mapping of `/proc/self/maps`.
#[derive(Debug, PartialEq, Eq)]
struct Mapping {
    start: u64,
    end: u64,
    executable: bool,
    offset: u64,
    path: String,
}

fn mappings(text: &str) -> Vec<Mapping> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let (start, end) = fields.next()?.split_once('-')?;
            let perms = fields.next()?;
            let offset = fields.next()?;
            let _device = fields.next()?;
            let _inode = fields.next()?;
            let path = fields.collect::<Vec<_>>().join(" ");
            // A library the compositor copied to load and then removed shows as `path (deleted)`.
            let path = match path.strip_suffix(" (deleted)") {
                Some(kept) => kept.to_owned(),
                None => path,
            };
            Some(Mapping {
                start: u64::from_str_radix(start, 16).ok()?,
                end: u64::from_str_radix(end, 16).ok()?,
                executable: perms.as_bytes().get(2) == Some(&b'x'),
                offset: u64::from_str_radix(offset, 16).ok()?,
                path,
            })
        })
        .collect()
}

/// Whether the bytes before a return address end in a call instruction: the address is where a call returns to.
/// `before` holds the eight bytes that precede the address, the one right before it last.
fn follows_a_call(before: [u8; 8]) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        // The byte `back` places before the address.
        let at = |back: usize| before[8 - back];
        // `ff /2` (call r/m64) whose ModRM byte names a register or a plain memory operand, with no displacement.
        let plain = |modrm: u8| {
            modrm & 0x38 == 0x10
                && (modrm >> 6 == 3 || (modrm >> 6 == 0 && !matches!(modrm & 7, 4 | 5)))
        };
        // call rel32; call r/m64 with no displacement, a one-byte one, a four-byte one, a rip-relative one, or a SIB byte.
        at(5) == 0xe8
            || (at(2) == 0xff && plain(at(1)))
            || (at(3) == 0xff && (at(2) == 0x14 || (matches!(at(2), 0x50..=0x57) && at(2) != 0x54)))
            || (at(4) == 0xff && at(3) == 0x54)
            || (at(6) == 0xff && (at(5) == 0x15 || (matches!(at(5), 0x90..=0x97) && at(5) != 0x94)))
            || (at(7) == 0xff && at(6) == 0x94)
    }
    #[cfg(target_arch = "aarch64")]
    {
        let word = u32::from_le_bytes([before[4], before[5], before[6], before[7]]);
        // bl imm26; blr xN.
        word >> 26 == 0b10_0101 || word & 0xffff_fc1f == 0xd63f_0000
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        let _ = before;
        true
    }
}

/// Where `address` lies, as `module+0xfileoffset` (`anon` for a mapping with no file), when a mapping holds it.
fn locate(maps: &[Mapping], address: u64) -> Option<String> {
    let map = maps
        .iter()
        .find(|map| map.start <= address && address < map.end)?;
    let module = if map.path.is_empty() {
        "anon"
    } else {
        map.path.as_str()
    };
    Some(format!("{module}+{:#x}", address - map.start + map.offset))
}

/// The return addresses on the thread's stack from `sp` up, as `module+0xfileoffset`, newest first.
fn stack(maps: &[Mapping], sp: u64) -> Option<Vec<String>> {
    let home = maps.iter().find(|map| map.start <= sp && sp < map.end)?;
    let memory = File::open("/proc/self/mem").ok()?;
    let length = usize::try_from(home.end - sp).ok()?.min(STACK_BYTES);
    let mut bytes = vec![0_u8; length];
    let read = memory.read_at(&mut bytes, sp).ok()?;
    bytes.truncate(read);
    let mut frames = Vec::new();
    for word in bytes.as_chunks::<8>().0 {
        let address = u64::from_le_bytes(*word);
        let Some(code) = maps
            .iter()
            .find(|map| map.executable && map.start <= address && address < map.end)
        else {
            continue;
        };
        let mut before = [0_u8; 8];
        if address < code.start + 8
            || memory.read_exact_at(&mut before, address - 8).is_err()
            || !follows_a_call(before)
        {
            continue;
        }
        frames.extend(locate(maps, address));
        if frames.len() == FRAMES {
            break;
        }
    }
    Some(frames)
}

/// What every thread but the plugin thread is doing: `name:state:wchan` and how many threads are alike, most first.
fn others(own: &str) -> String {
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
        return String::new();
    };
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for task in tasks.flatten() {
        let id = task.file_name().to_string_lossy().into_owned();
        if id == own {
            continue;
        }
        let base = task.path();
        let name = std::fs::read_to_string(base.join("comm")).unwrap_or_default();
        let state = std::fs::read_to_string(base.join("stat"))
            .ok()
            .and_then(|text| state_of(&text))
            .unwrap_or('?');
        let wchan = std::fs::read_to_string(base.join("wchan")).unwrap_or_default();
        let wchan = if wchan.is_empty() || wchan == "0" {
            "-"
        } else {
            wchan.as_str()
        };
        *seen
            .entry(format!("{}:{state}:{wchan}", name.trim()))
            .or_default() += 1;
    }
    let mut counted: Vec<(String, usize)> = seen.into_iter().collect();
    counted.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    counted
        .into_iter()
        .map(|(what, count)| {
            if count == 1 {
                what
            } else {
                format!("{what}x{count}")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// How many other threads of the process a look names in `blocked`, and how many frames each gets.
const BLOCKED_THREADS: usize = 6;
const BLOCKED_FRAMES: usize = 12;

/// The threads other than `own` that are in uninterruptible sleep, as `name:kernel function: frame frame ...` (the return addresses
/// on the stack, newest first, as `module+0xfileoffset`). A thread in that state is reading from the disk or waiting in a page fault
/// for a lock of the address space, and the plugin thread's wait is often behind it.
fn blocked_threads(own: &str, maps: &[Mapping]) -> String {
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
        return String::new();
    };
    let mut found = Vec::new();
    for task in tasks.flatten() {
        if found.len() == BLOCKED_THREADS {
            break;
        }
        if task.file_name().to_string_lossy() == own {
            continue;
        }
        let base = task.path();
        let state = std::fs::read_to_string(base.join("stat"))
            .ok()
            .and_then(|text| state_of(&text));
        if state != Some('D') {
            continue;
        }
        let name = std::fs::read_to_string(base.join("comm")).unwrap_or_default();
        let wchan = std::fs::read_to_string(base.join("wchan")).unwrap_or_default();
        let frames = std::fs::read_to_string(base.join("syscall"))
            .ok()
            .and_then(|raw| Syscall::parse(&raw))
            .and_then(|call| stack(maps, call.sp))
            .unwrap_or_default();
        found.push(format!(
            "{}:{}: {}",
            name.trim(),
            if wchan.is_empty() || wchan == "0" {
                "-"
            } else {
                wchan.as_str()
            },
            frames
                .iter()
                .take(BLOCKED_FRAMES)
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(" ")
        ));
    }
    found.join(" | ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn the_watchdog_is_off_without_the_timing_mode_and_the_limit_can_be_set() {
        assert_eq!(limit_of(None, None), None);
        assert_eq!(limit_of(Some("0"), Some("10")), None);
        assert_eq!(limit_of(Some("1"), None), Some(STALL_AFTER));
        assert_eq!(
            limit_of(Some("1"), Some("40")),
            Some(Duration::from_millis(40))
        );
        assert_eq!(limit_of(Some("all"), Some("0")), Some(STALL_AFTER));
        assert_eq!(limit_of(Some("true"), Some("many")), Some(STALL_AFTER));
        // `watch` is the watchdog alone: the turn log stays as it is without the mode.
        assert_eq!(limit_of(Some("watch"), None), Some(STALL_AFTER));
    }

    #[test]
    fn a_syscall_file_is_read_in_both_forms() {
        let blocked = "202 0x7f00 0x80 0x0 0x0 0x0 0x0 0x7ffd1234 0x7f11aabb";
        let call = Syscall::parse(blocked).expect("a blocked thread");
        assert_eq!(call.number, Some(202));
        assert_eq!(call.arguments.len(), 6);
        assert_eq!((call.sp, call.pc), (0x7ffd_1234, 0x7f11_aabb));
        assert!(call.words(&[]).starts_with("futex(202)"));
        let user = Syscall::parse("-1 0x7ffd1234 0x7f11aabb").expect("a thread in user code");
        assert_eq!(user.number, None);
        assert!(Syscall::parse("running").is_none());
        assert!(Syscall::parse("").is_none());
    }

    #[test]
    fn the_state_is_read_past_a_command_name_with_parentheses() {
        assert_eq!(state_of("12 (a) b) S 1 2 3"), Some('S'));
        assert_eq!(state_of("nothing"), None);
    }

    #[test]
    fn maps_lines_give_their_range_offset_and_path() {
        let text = "7f00-7f80 r-xp 00001000 08:01 42   /usr/lib/libx.so\n7ff0-8000 rw-p 00000000 00:00 0\n";
        let maps = mappings(text);
        assert_eq!(maps.len(), 2);
        assert_eq!(maps[0].start, 0x7f00);
        assert!(maps[0].executable);
        assert_eq!(maps[0].offset, 0x1000);
        assert_eq!(maps[0].path, "/usr/lib/libx.so");
        assert!(!maps[1].executable);
        assert!(maps[1].path.is_empty());
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn a_return_address_follows_a_call_instruction() {
        // A call rel32, a call through a register, through [rsp] and through [rip+disp32]; and a word of no-ops.
        assert!(follows_a_call([0, 0, 0, 0xe8, 1, 2, 3, 4]));
        assert!(follows_a_call([0, 0, 0, 0, 0, 0, 0xff, 0xd0]));
        assert!(follows_a_call([0, 0, 0, 0, 0, 0xff, 0x14, 0x24]));
        assert!(follows_a_call([0, 0, 0xff, 0x15, 1, 2, 3, 4]));
        assert!(!follows_a_call([0x90; 8]));
    }

    /// A thread blocked in a channel wait is looked at the way the watchdog looks at the plugin thread: asleep, in a system call,
    /// with frames of this very test binary on its stack.
    #[test]
    fn a_thread_blocked_in_a_wait_is_seen_asleep_with_its_frames() {
        let (ready, started) = mpsc::channel::<String>();
        let (release, wait) = mpsc::channel::<()>();
        let sleeper = std::thread::spawn(move || {
            let task = std::fs::read_link("/proc/thread-self")
                .unwrap()
                .to_str()
                .unwrap()
                .rsplit('/')
                .next()
                .unwrap()
                .to_owned();
            ready.send(task).unwrap();
            wait_here(&wait);
        });
        let task = started.recv().unwrap();
        // The thread needs a moment to get from the send into the wait.
        let mut dump = Dump::take(&task);
        for _ in 0..200 {
            if dump.state == "S" && dump.syscall.starts_with("futex") {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
            dump = Dump::take(&task);
        }
        assert_eq!(dump.state, "S", "{dump:?}");
        assert!(dump.syscall.starts_with("futex"), "{dump:?}");
        let me = std::env::current_exe().unwrap();
        let me = me.to_string_lossy();
        assert!(
            dump.frames
                .iter()
                .any(|frame| frame.starts_with(me.as_ref())),
            "a frame of the test binary on the stack: {dump:?}"
        );
        let line = dump.line(Duration::from_millis(300), 1);
        assert!(line.starts_with("shell: stalled callback (still running after 300 ms"));
        drop(release);
        sleeper.join().unwrap();
    }

    #[inline(never)]
    fn wait_here(wait: &mpsc::Receiver<()>) {
        let _ = wait.recv();
        std::hint::black_box(());
    }

    /// The task id of the calling thread, as `/proc/self/task` names it.
    fn this_task() -> String {
        std::fs::read_link("/proc/thread-self")
            .unwrap()
            .to_str()
            .unwrap()
            .rsplit('/')
            .next()
            .unwrap()
            .to_owned()
    }

    /// A thread blocked in a channel wait: its task id, what releases it and its handle.
    fn blocked_thread() -> (String, mpsc::Sender<()>, std::thread::JoinHandle<()>) {
        let (ready, started) = mpsc::channel::<String>();
        let (release, wait) = mpsc::channel::<()>();
        let sleeper = std::thread::spawn(move || {
            ready.send(this_task()).unwrap();
            wait_here(&wait);
        });
        (started.recv().unwrap(), release, sleeper)
    }

    /// The watchdog's ticks over a callback during which the plugin thread sleeps: every tick counts the sleep by the kernel function,
    /// and once it has lasted [`SLEEP_LOOK`] one `slept in callback` line carries the thread's stack, with no look of the callback's
    /// own ([`STALL_AFTER`]) being due.
    #[test]
    fn a_sleep_inside_a_callback_is_counted_and_gets_a_stack() {
        let (task, release, sleeper) = blocked_thread();
        let gauge = Arc::new(Gauge::new());
        let _armed = gauge.arm();
        let mut watch = Watch::default();
        let mut lines = Vec::new();
        let began = Instant::now();
        while !lines
            .iter()
            .any(|line: &String| line.starts_with("shell: slept in callback"))
        {
            assert!(
                began.elapsed() < Duration::from_secs(10),
                "no line: {lines:?}"
            );
            lines.extend(watch.tick(&gauge, &task, Duration::from_secs(600)));
            std::thread::sleep(SAMPLE);
        }
        // The callback is far from the limit of its own look, and the stack names this test binary.
        assert!(
            !lines
                .iter()
                .any(|line| line.starts_with("shell: stalled callback"))
        );
        let line = lines
            .iter()
            .find(|line| line.starts_with("shell: slept in callback"))
            .unwrap();
        assert!(line.contains("state=S"), "{line}");
        let me = std::env::current_exe().unwrap();
        assert!(line.contains(me.to_string_lossy().as_ref()), "{line}");
        let slept = gauge.slept_in();
        assert!(slept.starts_with(" slept_in=[S:"), "{slept:?}");
        assert!(
            slept.contains(&format!(" sample_ms={} watch_looks=", SAMPLE.as_millis())),
            "{slept:?}"
        );
        assert!(slept.contains(" watch_gap_ms="), "{slept:?}");
        // One sleep is one stack, however long it goes on.
        let again = (0..10).flat_map(|_| {
            std::thread::sleep(SAMPLE);
            watch.tick(&gauge, &task, Duration::from_secs(600))
        });
        assert_eq!(again.count(), 0);
        drop(release);
        sleeper.join().unwrap();
    }

    /// A thread that is on a CPU is not counted asleep, and nothing is counted while no callback runs.
    #[test]
    fn a_thread_on_a_cpu_or_between_callbacks_is_not_counted_asleep() {
        let gauge = Arc::new(Gauge::new());
        let (task, release, sleeper) = blocked_thread();
        let mut watch = Watch::default();
        for _ in 0..6 {
            assert!(
                watch
                    .tick(&gauge, &task, Duration::from_secs(600))
                    .is_empty()
            );
            std::thread::sleep(SAMPLE);
        }
        assert_eq!(gauge.slept_in(), "", "no callback runs");
        drop(release);
        sleeper.join().unwrap();
        // A thread that never leaves its CPU is found running or in the run queue, never asleep.
        let go = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let (ready, started) = mpsc::channel::<String>();
        let spinner = {
            let go = Arc::clone(&go);
            std::thread::spawn(move || {
                ready.send(this_task()).unwrap();
                while go.load(Ordering::Acquire) {
                    std::hint::spin_loop();
                }
            })
        };
        let spinning = started.recv().unwrap();
        let _armed = gauge.arm();
        let mut watch = Watch::default();
        for _ in 0..30 {
            assert!(
                watch
                    .tick(&gauge, &spinning, Duration::from_secs(600))
                    .is_empty()
            );
            std::thread::sleep(SAMPLE);
        }
        let seen = gauge.slept_in();
        assert!(
            !seen.contains("slept_in"),
            "a thread on a CPU is not asleep: {seen:?}"
        );
        assert!(
            seen.contains(" watch_looks="),
            "the looks the watchdog made are counted: {seen:?}"
        );
        go.store(false, Ordering::Release);
        spinner.join().unwrap();
    }

    #[test]
    fn the_gauge_times_the_outermost_callback_only() {
        let gauge = Arc::new(Gauge::new());
        assert!(gauge.running().is_none());
        let outer = gauge.arm();
        let (mark, _) = gauge.running().expect("a callback runs");
        std::thread::sleep(Duration::from_millis(15));
        let inner = gauge.arm();
        drop(inner);
        let (again, held) = gauge.running().expect("the outer callback still runs");
        assert_eq!(mark, again);
        assert!(held >= Duration::from_millis(15));
        drop(outer);
        assert!(gauge.running().is_none());
        let _next = gauge.arm();
        assert_ne!(gauge.running().unwrap().0, mark);
    }
}
