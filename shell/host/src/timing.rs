//! What each turn of the shell costs the plugin thread.
//!
//! Every native plugin's callbacks run on one thread, so a turn that takes long delays every other plugin and the frames of the
//! compositor behind them (`design/shell.md`, "Where painting runs"). The shell times each turn and splits it into the parts
//! that matter: reading events and running deadlines, the content's `render` (layout, paint, comparison with the last frame),
//! and the picture write itself (`set_pixels`).
//!
//! Two clocks are read: the wall clock, and the thread's own CPU time. The budget is judged on the CPU time: time spent waiting for
//! a CPU is not CPU time, so a loaded machine does not inflate a turn. A virtual machine whose host is busy does: it takes the
//! virtual CPU from a thread that is running and the guest charges the time to the thread's own clock, with no run-queue wait and no
//! sleep to show for it (6 to 70 ms at a time on the build machine, depending on its load). Such a stall hits turns at random, so a
//! slow turn is not a defect of the plugin by itself: the session tests judge a log by how often each kind of turn is slow against
//! the rate of stalls that a canary measures on the machine (`tests/desktop/bxdesktop/logs.py`, `judge_turns`). The slow-turn line
//! therefore carries `runnable_wait_us`, `voluntary_switches` and `forced_switches` of the thread over the turn, to be classified from
//! the log alone, and `first_paints`, how many nodes the turn gave their first picture (such a turn happens once for each node, and the
//! judge treats it as a kind of its own).
//!
//! Production pays for this in every turn, so [`Meter`] reads the thread's scheduler figures with one `getrusage(RUSAGE_THREAD)` and
//! one `pread` of a `schedstat` descriptor that each thread opens once: two system calls and no allocation at a turn's start, and the same
//! two again only for a turn that is logged (`shell/host/tests/meter_contract.rs` guards the allocation). Where either read fails the
//! figures are unknown, not zero: the line says `scheduler_unmeasured=1` and the judge treats the turn as unmeasured.
//!
//! - A turn whose CPU time, not counting the picture writes, passes the budget ([`BUDGET`], or `BINGUX_SHELL_TURN_BUDGET_MS`) is
//!   logged as a warning starting `shell: slow turn`, always. The session tests fail on one.
//! - A picture write is a copy of the whole picture, so it has a budget of its own, in time for each million pixels
//!   ([`WRITE_MS_PER_MPX`]); a turn that writes more than that is logged as `shell: slow write`. The session tests fail on one.
//! - With `BINGUX_SHELL_TIMING=1` every turn that painted or took 0.3 ms of CPU time, and the first picture of each node, is logged at info level as
//!   `shell-turn ...` and `shell-first-paint ...`, one `key=value` list a line, for `tests/desktop/shell-turns.py`.

use std::collections::BTreeSet;
use std::os::unix::fs::FileExt;
use std::time::{Duration, Instant};

use crate::stage::Nid;

/// A start whose steps took this much CPU time logs them (`shell-laps`, [`Laps`]).
pub const LAPS_FLOOR: Duration = Duration::from_millis(1);

/// The most CPU time one turn may take: well under a frame of a 60 Hz output (16.7 ms), so a turn of any plugin never makes a
/// frame late by itself, and several plugins' turns in a row still fit.
pub const BUDGET: Duration = Duration::from_millis(5);

/// The most CPU time a picture write may take for each million pixels of picture, in milliseconds: the plugin thread copies the whole
/// picture whatever its damage, 3.5 ms for a million pixels was measured on a machine at four times its cores in load, and a write
/// is allowed some 70% more than that, with 1 ms over for a small one.
pub const WRITE_MS_PER_MPX: f64 = 6.0;

/// How much CPU time a turn keeps painting for before it leaves the panes still owed a picture to the next turn: a pane is never split, so a
/// turn can pass this by one picture, but not by two.
pub const SLICE: Duration = Duration::from_millis(3);

/// How many pixels of pictures one turn writes before it leaves the rest to the next turn. The plugin thread copies a whole
/// picture for each write, whatever its damage (about 3 ms of CPU for a million pixels on a busy machine), so this keeps the
/// writes of a turn to about one budget: one tile of a cover ([`crate::place::TILE_PIXELS`]).
pub const PIXELS_PER_TURN: u64 = 2_200_000;

/// How much to log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Only the turns over the budget.
    Budget,
    /// Every turn that painted, and each node's first picture.
    Every,
}

/// The parts of one painted picture.
#[derive(Clone, Copy, Debug, Default)]
pub struct Painted {
    /// The content's `render`, in all.
    pub render: Duration,
    /// Layout, paint and comparison inside the render, in milliseconds (zero when the content does not say).
    pub stages: [f64; 3],
    /// The `set_pixels` call.
    pub write: Duration,
    /// The CPU time of the `set_pixels` call.
    pub write_cpu: Duration,
    /// The pixels the write named (the whole picture when it had no damage list).
    pub pixels: u64,
    /// The pixels of the whole picture, which is what the write copies.
    pub picture: u64,
}

/// What a turn went over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
    /// Neither budget.
    Nothing,
    /// The turn's CPU time, not counting the picture writes, passed [`BUDGET`].
    Turn,
    /// The picture writes took more CPU time than [`WRITE_MS_PER_MPX`] allows.
    Write,
}

/// The parts of a turn other than painting.
#[derive(Clone, Copy, Debug)]
pub enum Part {
    /// Reading what the compositor sent and handling it (input, outputs, motion ends).
    Events,
    /// Making, moving and removing the surfaces' nodes and contents (a root is built here when an output arrives).
    Reconcile,
    /// Key repeats and the deadlines of closing popups and motion.
    Deadlines,
    /// The contents' requests: popups opening and closing, windows' views, reserving room. A popup's root is built here.
    Requests,
    /// A content's `tick`: a root built a moment ago does its first pump here.
    Tick,
}

#[derive(Debug, Default)]
struct Tally {
    parts: [Duration; 5],
    render: Duration,
    write: Duration,
    write_cpu: Duration,
    stages: [f64; 3],
    painted: u32,
    pixels: u64,
    pixels_written: u64,
    first_paints: u32,
    /// Each kind of request served this turn: its time and how many.
    requests: Vec<(&'static str, Duration, usize)>,
}

/// The shell's timer.
#[derive(Debug)]
pub struct Timing {
    mode: Mode,
    budget: Duration,
    write_ms_per_mpx: f64,
    /// The thread's clocks, switches and run-queue wait since the turn began: set while a turn runs.
    meter: Option<Meter>,
    tally: Tally,
    seen: BTreeSet<Nid>,
}

impl Default for Timing {
    fn default() -> Self {
        Self::from_env()
    }
}

/// Reads `BINGUX_SHELL_TIMING`: whether every turn is logged, or only the ones over the budget.
pub fn mode_from_env() -> Mode {
    match std::env::var("BINGUX_SHELL_TIMING").as_deref() {
        Ok("1" | "true" | "all") => Mode::Every,
        _ => Mode::Budget,
    }
}

/// Reads `BINGUX_SHELL_TURN_BUDGET_MS`: how much CPU time a turn may take, [`BUDGET`] when it is not set.
pub fn budget_from_env() -> Duration {
    std::env::var("BINGUX_SHELL_TURN_BUDGET_MS")
        .ok()
        .and_then(|text| text.parse::<f64>().ok())
        .filter(|ms| *ms > 0.0)
        .map_or(BUDGET, |ms| Duration::from_secs_f64(ms / 1000.0))
}

impl Timing {
    /// Reads `BINGUX_SHELL_TIMING` and `BINGUX_SHELL_TURN_BUDGET_MS`.
    pub fn from_env() -> Self {
        let mode = mode_from_env();
        let budget = budget_from_env();
        time_stages();
        Self {
            mode,
            budget,
            write_ms_per_mpx: WRITE_MS_PER_MPX,
            meter: None,
            tally: Tally::default(),
            seen: BTreeSet::new(),
        }
    }

    /// Marks the start of a turn.
    pub fn begin(&mut self) {
        // What was recorded since the last turn belongs to no turn of ours.
        let _ = take_stages();
        let _ = take_pump();
        let _ = take_components();
        let _ = crate::gnoblin_stage::take_calls();
        // The meter reads the thread's scheduler figures before its own clocks, so that reading them is not part of the turn.
        self.meter = Some(Meter::start());
        self.tally = Tally::default();
    }

    /// Adds the time since `since` to `part`.
    pub fn part(&mut self, part: Part, since: Instant) {
        self.tally.parts[part as usize] += since.elapsed();
    }

    /// Adds the time since `since` to the requests of `kind` (a part of [`Part::Requests`]): a turn line says which kinds the
    /// time went to (`requests_by=`).
    pub fn request(&mut self, kind: &'static str, since: Instant) {
        let spent = since.elapsed();
        match self
            .tally
            .requests
            .iter_mut()
            .find(|(name, ..)| *name == kind)
        {
            Some((_, time, count)) => {
                *time += spent;
                *count += 1;
            }
            None => self.tally.requests.push((kind, spent, 1)),
        }
    }

    /// Adds a render that wrote nothing (no damage).
    pub fn rendered(&mut self, render: Duration, stages: [f64; 3]) {
        self.tally.render += render;
        for (sum, part) in self.tally.stages.iter_mut().zip(stages) {
            *sum += part;
        }
    }

    /// Adds one picture's parts to the turn. Answers whether it is the first picture of `node` (and says so in `Every` mode only).
    pub fn painted(&mut self, node: Nid, parts: &Painted) -> Option<FirstPaint> {
        self.tally.render += parts.render;
        self.tally.write += parts.write;
        self.tally.write_cpu += parts.write_cpu;
        for (sum, part) in self.tally.stages.iter_mut().zip(parts.stages) {
            *sum += part;
        }
        self.tally.painted += 1;
        self.tally.pixels += parts.pixels;
        self.tally.pixels_written += parts.picture;
        // Kept in every mode: the line of a slow turn says it held a node's first picture (`first_paints`), and the turn judge
        // judges those turns apart from the steady state (`tests/desktop/bxdesktop/logs.py`). One lookup for each picture; an
        // insert (and its allocation) only for a node the host has not painted before.
        let first = self.seen.insert(node);
        self.tally.first_paints += u32::from(first);
        (self.mode == Mode::Every && first).then_some(FirstPaint {
            render: parts.render,
            write: parts.write,
            stages: parts.stages,
            pixels: parts.pixels,
        })
    }

    /// Marks the end of a turn: the line to log and what it is over (`Over::Nothing` for a turn that is only worth a line in
    /// `Every` mode), or `None` for a turn that is not worth one.
    pub fn end(&mut self) -> Option<(Over, String)> {
        let meter = self.meter.take()?;
        let wall = meter.wall();
        let cpu = thread_cpu().saturating_sub(meter.cpu);
        let paint_cpu = cpu.saturating_sub(self.tally.write_cpu);
        let allowed = Duration::from_secs_f64(
            (self.write_ms_per_mpx * self.tally.pixels_written as f64 / 1e6 + 1.0) / 1000.0,
        );
        let over = if paint_cpu > self.budget {
            Over::Turn
        } else if self.tally.write_cpu > allowed {
            Over::Write
        } else {
            Over::Nothing
        };
        // In `Every` mode a turn that painted is worth a line, and so is one that did not but took long enough to matter to the
        // plugins that share the thread: the turn that builds a root and leaves its first frame to the next paints nothing.
        let worth = over != Over::Nothing
            || (self.mode == Mode::Every
                && (self.tally.painted > 0 || cpu >= Duration::from_micros(300)));
        if !worth {
            return None;
        }
        let tally = &self.tally;
        let (stage, calls) = crate::gnoblin_stage::take_calls();
        let pump = take_pump();
        let components_text = components_field(take_components());
        let requests_text = requests_field(&tally.requests);
        let micros = |d: Duration| d.as_micros();
        let ms = |v: f64| (v * 1000.0) as u64;
        let other =
            wall.saturating_sub(tally.render + stage + tally.parts.iter().sum::<Duration>());
        let line = format!(
            "total_us={} cpu_us={} render_us={} layout_us={} paint_us={} compare_us={} write_us={} write_cpu_us={} stage_us={} stage_calls={} events_us={} reconcile_us={} deadlines_us={} requests_us={} tick_us={} build_us={} apply_us={} fonts_us={} measure_us={} tasks_us={} input_us={} access_us={} root_globals_us={} root_fonts_us={} root_pump_us={} other_us={}{}{} painted={} pixels={} first_paints={}",
            micros(wall),
            micros(cpu),
            micros(tally.render),
            ms(tally.stages[0]),
            ms(tally.stages[1]),
            ms(tally.stages[2]),
            micros(tally.write),
            micros(tally.write_cpu),
            micros(stage),
            calls,
            micros(tally.parts[0]),
            micros(tally.parts[1]),
            micros(tally.parts[2]),
            micros(tally.parts[3]),
            micros(tally.parts[4]),
            ms(pump[0]),
            ms(pump[1]),
            ms(pump[2]),
            ms(pump[3]),
            ms(pump[4]),
            ms(pump[5]),
            ms(pump[6]),
            ms(pump[7]),
            ms(pump[8]),
            ms(pump[9]),
            micros(other),
            requests_text,
            components_text,
            tally.painted,
            tally.pixels,
            tally.first_paints,
        );
        // How the thread spent the turn besides its CPU time, so that a line can be told from the log alone: a stall of the machine is
        // charged to the CPU time and leaves no wait (`docs/desktop-testing.md`, "The turn budget").
        let line = format!("{line} {}", meter.spent().turn_fields());
        Some((over, line))
    }

    /// Sets the budget, for a test that needs a turn to pass it.
    pub fn set_budget(&mut self, budget: Duration) {
        self.budget = budget;
    }

    /// Sets how much CPU time a write may take for each million pixels, for a test whose fake compositor and contents are slower.
    pub fn set_write_budget(&mut self, ms_per_mpx: f64) {
        self.write_ms_per_mpx = ms_per_mpx;
    }

    /// The thread's CPU time since the turn began, zero between turns: what the turn's slice is counted in, so that a loaded
    /// machine does not cut turns short.
    pub fn elapsed(&self) -> Duration {
        self.meter.map_or(Duration::ZERO, |meter| {
            thread_cpu().saturating_sub(meter.cpu)
        })
    }

    /// The budget.
    pub fn budget(&self) -> Duration {
        self.budget
    }

    /// Whether every turn that painted is logged (`BINGUX_SHELL_TIMING=1`).
    pub fn every(&self) -> bool {
        self.mode == Mode::Every
    }
}

/// The first picture a node was given.
#[derive(Clone, Copy, Debug)]
pub struct FirstPaint {
    render: Duration,
    write: Duration,
    stages: [f64; 3],
    pixels: u64,
}

impl FirstPaint {
    /// The line for the log.
    pub fn line(&self, node: Nid) -> String {
        format!(
            "node={} render_us={} layout_us={} paint_us={} compare_us={} write_us={} pixels={}",
            node.0,
            self.render.as_micros(),
            (self.stages[0] * 1000.0) as u64,
            (self.stages[1] * 1000.0) as u64,
            (self.stages[2] * 1000.0) as u64,
            self.write.as_micros(),
            self.pixels,
        )
    }
}

/// The calling thread's CPU time so far.
pub fn thread_cpu() -> Duration {
    let now = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
    Duration::new(now.tv_sec.unsigned_abs(), now.tv_nsec.unsigned_abs() as u32)
}

/// The monotonic clock in microseconds (`CLOCK_MONOTONIC`, which `time.monotonic()` reads in a test), for lines that a test sets
/// beside the times of the frames the compositor presented.
pub fn mono_us() -> u64 {
    let now = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    now.tv_sec.unsigned_abs() * 1_000_000 + now.tv_nsec.unsigned_abs() / 1000
}

/// A callback that holds the plugin thread for this long in wall time is logged, whatever it spent its CPU time on: the thread
/// serves every plugin of the compositor, and Gnoblin strikes a callback at 2 s.
pub const SLOW_CALLBACK: Duration = Duration::from_millis(100);

/// How long the calling thread has waited runnable for a CPU so far: the second field of its `schedstat`, in nanoseconds. `None`
/// where the file cannot be opened or read (a restricted `/proc`, a filter on the system calls): the figure is then unknown, which is
/// not the same as a wait of nothing.
///
/// The file is opened once for each thread and read with `pread` into a buffer on the stack: a turn pays one system call and no
/// allocation (a read of the file by name is an open, a read and a close, and a `String`). A thread's `schedstat` shows that
/// thread's figures to whoever reads it, so the descriptor is the thread's own for as long as the thread lives.
fn runnable_wait() -> Option<Duration> {
    thread_local! {
        static SCHEDSTAT: Option<std::fs::File> = std::fs::File::open("/proc/thread-self/schedstat").ok();
    }
    SCHEDSTAT
        .with(|file| {
            let mut text = [0u8; 96];
            let read = file.as_ref()?.read_at(&mut text, 0).ok()?;
            wait_of(&text[..read])
        })
        .map(Duration::from_nanos)
}

/// The run-queue wait, in nanoseconds, of a `schedstat` text (`<on cpu ns> <waiting ns> <timeslices>`).
fn wait_of(schedstat: &[u8]) -> Option<u64> {
    std::str::from_utf8(schedstat)
        .ok()?
        .split_ascii_whitespace()
        .nth(1)?
        .parse()
        .ok()
}

/// What the kernel counts of the calling thread that tells a sleep from time the machine took: how often it gave up its CPU of its
/// own accord (a lock, a read, a futex: the code waited for something), how often it was taken off one, and the page faults that
/// went to disk.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Counts {
    voluntary_switches: u64,
    forced_switches: u64,
    major_faults: u64,
}

impl Counts {
    /// The counts of the calling thread now, from one `getrusage(RUSAGE_THREAD)`: a system call with no text to format or parse.
    /// `None` where the call fails: a count of zero would read as a thread that never blocked.
    fn now() -> Option<Self> {
        let count = |value: std::ffi::c_long| u64::try_from(value).unwrap_or(0);
        let usage =
            nix::sys::resource::getrusage(nix::sys::resource::UsageWho::RUSAGE_THREAD).ok()?;
        Some(Self {
            voluntary_switches: count(usage.voluntary_context_switches()),
            forced_switches: count(usage.involuntary_context_switches()),
            major_faults: count(usage.major_page_faults()),
        })
    }

    fn since(self, earlier: Self) -> Self {
        Self {
            voluntary_switches: self
                .voluntary_switches
                .saturating_sub(earlier.voluntary_switches),
            forced_switches: self.forced_switches.saturating_sub(earlier.forced_switches),
            major_faults: self.major_faults.saturating_sub(earlier.major_faults),
        }
    }
}

/// A stopwatch for one stretch of the plugin thread that tells waiting for a CPU from waiting for something else.
///
/// The CPU budget of a turn is judged on the thread's own CPU time, which waiting for a CPU does not count: a wall time that is
/// far longer than the CPU time is either the thread sitting runnable in the run queue (contention: the machine's, not the
/// plugin's) or it sleeping, which is a wait the code chose or was made to take (a lock, a channel, a file, a child, a call to
/// the compositor). [`Spent`] says which, and the kernel's counts of the thread's switches and faults ([`Spent::line`]) say whether
/// it slept at all. A machine that is oversubscribed (a virtual machine whose host is busy) takes time from a thread that never
/// blocked: from a thread that is running the guest charges it to the thread's CPU time (a slow turn with no run-queue wait), and
/// from one that is waking it shows as time asleep with few switches.
#[derive(Clone, Copy, Debug)]
pub struct Meter {
    wall: Instant,
    cpu: Duration,
    /// The scheduler figures at the start, when both could be read.
    scheduler: Option<(Duration, Counts)>,
}

/// What a [`Meter`] saw.
#[derive(Clone, Copy, Debug)]
pub struct Spent {
    /// Wall time.
    pub wall: Duration,
    /// The thread's CPU time.
    pub cpu: Duration,
    /// Time the thread was runnable but had no CPU: the run queue. Zero when `measured` is false.
    pub runnable_wait: Duration,
    counts: Counts,
    /// Whether the scheduler figures were read at both ends of the stretch. When they were not, `runnable_wait` and the counts are
    /// zeros that mean nothing, and a line says `scheduler_unmeasured=1` instead of them.
    pub measured: bool,
}

/// The field a line carries in place of the scheduler figures when they could not be read: the judge treats the turn as unmeasured
/// (inconclusive), not as a thread that never blocked.
pub const UNMEASURED_FIELD: &str = "scheduler_unmeasured=1";

impl Meter {
    /// Starts counting at this thread, now. The thread's scheduler figures are read first, so that reading them is not part of the
    /// stretch the clocks measure: two system calls and no allocation (`runnable_wait`, `Counts::now`).
    pub fn start() -> Self {
        let scheduler = runnable_wait().zip(Counts::now());
        Self {
            wall: Instant::now(),
            cpu: thread_cpu(),
            scheduler,
        }
    }

    /// The wall time since [`Meter::start`].
    pub fn wall(&self) -> Duration {
        self.wall.elapsed()
    }

    /// The thread's CPU time since [`Meter::start`]: one clock read, no scheduler figures.
    pub fn cpu(&self) -> Duration {
        thread_cpu().saturating_sub(self.cpu)
    }

    /// What has passed since [`Meter::start`]. The scheduler figures cost two system calls: ask only for a stretch that is to be
    /// logged.
    pub fn spent(&self) -> Spent {
        let wall = self.wall.elapsed();
        let cpu = thread_cpu().saturating_sub(self.cpu);
        let now = runnable_wait().zip(Counts::now());
        let (runnable_wait, counts, measured) = match self.scheduler.zip(now) {
            Some(((wait, counts), (wait_now, counts_now))) => (
                wait_now.saturating_sub(wait),
                counts_now.since(counts),
                true,
            ),
            None => (Duration::ZERO, Counts::default(), false),
        };
        Spent {
            wall,
            cpu,
            runnable_wait,
            counts,
            measured,
        }
    }
}

impl Spent {
    /// The part of the wall time spent neither on a CPU nor waiting for one: asleep, blocked on something. `None` when the
    /// scheduler figures were not read: without the run-queue wait every wait would read as a sleep.
    pub fn asleep(&self) -> Option<Duration> {
        self.measured.then(|| {
            self.wall
                .saturating_sub(self.cpu)
                .saturating_sub(self.runnable_wait)
        })
    }

    /// How often the thread gave up its CPU of its own accord during the stretch. Zero with an `asleep` time of tens of
    /// milliseconds means the thread never blocked: the time went to the machine, not to a wait in the code. `None` when the counts
    /// were not read (a zero would say the thread never blocked).
    pub fn voluntary_switches(&self) -> Option<u64> {
        self.measured.then_some(self.counts.voluntary_switches)
    }

    /// The fields that tell the line of a slow turn from a stall of the machine (`runnable_wait_us`, `voluntary_switches`,
    /// `forced_switches`), for a line that has the turn's own wall and CPU time already; `scheduler_unmeasured=1` instead when they
    /// could not be read.
    pub fn turn_fields(&self) -> String {
        if !self.measured {
            return UNMEASURED_FIELD.to_string();
        }
        format!(
            "runnable_wait_us={} voluntary_switches={} forced_switches={}",
            self.runnable_wait.as_micros(),
            self.counts.voluntary_switches,
            self.counts.forced_switches,
        )
    }

    /// `key=value` fields for a log line.
    pub fn line(&self) -> String {
        if !self.measured {
            return format!(
                "wall_us={} cpu_us={} {UNMEASURED_FIELD}",
                self.wall.as_micros(),
                self.cpu.as_micros(),
            );
        }
        format!(
            "wall_us={} cpu_us={} runnable_wait_us={} asleep_us={} voluntary_switches={} forced_switches={} major_faults={}",
            self.wall.as_micros(),
            self.cpu.as_micros(),
            self.runnable_wait.as_micros(),
            self.wall
                .saturating_sub(self.cpu)
                .saturating_sub(self.runnable_wait)
                .as_micros(),
            self.counts.voluntary_switches,
            self.counts.forced_switches,
            self.counts.major_faults,
        )
    }
}

/// Where the CPU time of a stretch of one thread went, in named steps: `lap` closes the step that ran since the last one. A long
/// start logs its steps (`shell-laps`), so that a slow entry can be told apart from the log alone.
#[derive(Debug)]
pub struct Laps {
    last: Duration,
    steps: Vec<(&'static str, u128)>,
}

impl Laps {
    pub fn begin() -> Self {
        Self {
            last: thread_cpu(),
            steps: Vec::new(),
        }
    }

    pub fn lap(&mut self, what: &'static str) {
        let now = thread_cpu();
        self.steps
            .push((what, now.saturating_sub(self.last).as_micros()));
        self.last = now;
    }

    /// `name total_us=<n> step=<us> ...` (steps of 100 us or more), or `None` when the steps took less than `floor` in all.
    pub fn line(&self, name: &str, floor: Duration) -> Option<String> {
        let total: u128 = self.steps.iter().map(|(_, spent)| spent).sum();
        if total < floor.as_micros() {
            return None;
        }
        let parts: Vec<String> = self
            .steps
            .iter()
            .filter(|(_, spent)| *spent >= 100)
            .map(|(step, spent)| format!("{step}={spent}"))
            .collect();
        Some(format!("{name} total_us={total} {}", parts.join(" ")))
    }
}

/// Starts the content library's own stage timers (layout, paint, comparison), when there is one.
pub fn time_stages() {
    #[cfg(feature = "embed")]
    bingux_ui::embed::time_frame_stages();
}

/// The passes of the content library's pumps since the last call, in milliseconds: building the tree, applying it, fonts, layout.
pub fn take_pump() -> [f64; 10] {
    #[cfg(feature = "embed")]
    {
        let stages = bingux_ui::embed::take_pump_stages();
        [
            stages.build_ms,
            stages.apply_ms,
            stages.fonts_ms,
            stages.measure_ms,
            stages.tasks_ms,
            stages.events_ms,
            stages.access_ms,
            stages.root_globals_ms,
            stages.root_fonts_ms,
            stages.root_pump_ms,
        ]
    }
    #[cfg(not(feature = "embed"))]
    [0.0; 10]
}

/// How long each component's own render took on this thread since the last call: `(type name, milliseconds, renders)`, longest first.
pub fn take_components() -> Vec<(String, f64, usize)> {
    #[cfg(feature = "embed")]
    return bingux_ui::embed::take_component_times();
    #[cfg(not(feature = "embed"))]
    Vec::new()
}

/// The ` components=name:ms:count,...` field of a turn line: the six longest components of at least 0.3 ms, or nothing.
fn components_field(list: Vec<(String, f64, usize)>) -> String {
    let parts: Vec<String> = list
        .into_iter()
        .filter(|(_, ms, _)| *ms >= 0.3)
        .take(6)
        .map(|(name, ms, count)| {
            let short = name.rsplit("::").next().unwrap_or(&name);
            format!("{short}:{ms:.1}:{count}")
        })
        .collect();
    if parts.is_empty() {
        String::new()
    } else {
        format!(" components={}", parts.join(","))
    }
}

/// The ` requests_by=kind:ms:count,...` field of a turn line: the kinds of request that took 0.3 ms or more, longest first, or
/// nothing. A kind may hold another's time (`popup build` is a part of `OpenPopupWith`).
fn requests_field(list: &[(&'static str, Duration, usize)]) -> String {
    let mut kept: Vec<_> = list
        .iter()
        .filter(|(_, time, _)| *time >= Duration::from_micros(300))
        .collect();
    kept.sort_by_key(|entry| std::cmp::Reverse(entry.1));
    if kept.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = kept
        .into_iter()
        .take(4)
        .map(|(kind, time, count)| {
            format!(
                "{}:{:.1}:{count}",
                kind.replace(' ', "_"),
                time.as_secs_f64() * 1e3
            )
        })
        .collect();
    format!(" requests_by={}", parts.join(","))
}

/// Layout, paint and comparison times since the last call, in milliseconds.
pub fn take_stages() -> [f64; 3] {
    #[cfg(feature = "embed")]
    {
        let stages = bingux_ui::embed::take_frame_stages();
        [
            stages.layout_ms.iter().sum(),
            stages.paint_ms.iter().sum(),
            stages.compare_ms.iter().sum(),
        ]
    }
    #[cfg(not(feature = "embed"))]
    [0.0; 3]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spin(time: Duration) {
        let until = thread_cpu() + time;
        while thread_cpu() < until {
            std::hint::spin_loop();
        }
    }

    #[test]
    fn a_turn_over_the_budget_is_reported_with_where_the_time_went() {
        let mut timing = Timing::from_env();
        timing.set_budget(Duration::from_millis(5));
        timing.begin();
        spin(Duration::from_millis(12));
        let (over, line) = timing
            .end()
            .expect("a turn that is over its budget is reported");
        assert_eq!(over, Over::Turn);
        for field in [
            "total_us=",
            "cpu_us=",
            "render_us=",
            "layout_us=",
            "paint_us=",
            "compare_us=",
            "write_us=",
            "write_cpu_us=",
            "stage_us=",
            "stage_calls=",
            "events_us=",
            "reconcile_us=",
            "deadlines_us=",
            "requests_us=",
            "tick_us=",
            "other_us=",
            "painted=",
            "pixels=",
            "first_paints=",
            " runnable_wait_us=",
            " voluntary_switches=",
            " forced_switches=",
        ] {
            assert!(line.contains(field), "the line says {field}: {line}");
        }
    }

    #[test]
    fn a_turn_under_the_budget_is_not_reported_unless_every_turn_is_asked_for() {
        let mut timing = Timing::from_env();
        timing.set_budget(Duration::from_secs(5));
        timing.begin();
        spin(Duration::from_millis(1));
        assert!(timing.end().is_none() || timing.mode == Mode::Every);
    }

    /// A stretch the log calls asleep is a wait of the code's only when the thread gave up its CPU: the count says which.
    #[test]
    fn a_stretch_that_sleeps_counts_a_voluntary_switch_and_one_that_spins_counts_none() {
        let meter = Meter::start();
        std::thread::sleep(Duration::from_millis(30));
        let slept = meter.spent();
        assert!(
            slept.voluntary_switches() >= Some(1),
            "a sleep gives up the CPU: {}",
            slept.line()
        );
        assert!(
            slept.asleep() >= Some(Duration::from_millis(20)),
            "{}",
            slept.line()
        );

        let meter = Meter::start();
        spin(Duration::from_millis(30));
        let spun = meter.spent();
        assert_eq!(
            spun.voluntary_switches(),
            Some(0),
            "a thread that only computes never blocks: {}",
            spun.line()
        );
        assert!(
            spun.line().contains(" voluntary_switches=0 "),
            "{}",
            spun.line()
        );
    }

    /// A scheduler figure that could not be read is unknown, not zero: a zero count reads as a thread that never blocked, and a zero
    /// run-queue wait makes every wait a sleep.
    #[test]
    fn figures_that_could_not_be_read_are_unmeasured_and_not_zero() {
        let unread = Spent {
            wall: Duration::from_millis(80),
            cpu: Duration::from_millis(6),
            runnable_wait: Duration::ZERO,
            counts: Counts::default(),
            measured: false,
        };
        assert_eq!(unread.asleep(), None);
        assert_eq!(unread.voluntary_switches(), None);
        assert_eq!(unread.turn_fields(), UNMEASURED_FIELD);
        for line in [unread.line(), unread.turn_fields()] {
            for field in ["runnable_wait_us=", "voluntary_switches=", "asleep_us="] {
                assert!(!line.contains(field), "{field} is absent from: {line}");
            }
            assert!(line.contains("scheduler_unmeasured=1"), "{line}");
        }
        // A meter that started without them cannot difference them at the end.
        let mut meter = Meter::start();
        meter.scheduler = None;
        assert!(!meter.spent().measured);
    }

    #[test]
    fn the_run_queue_wait_is_the_second_field_of_the_schedstat() {
        assert_eq!(wait_of(b"123456 7890 42\n"), Some(7890));
        assert_eq!(wait_of(b"123456"), None);
        assert_eq!(wait_of(b""), None);
    }

    /// The first picture of a node is counted in every mode, and only once: the line of a slow turn says it held one.
    #[test]
    fn a_turn_counts_the_nodes_it_painted_for_the_first_time() {
        let mut timing = Timing::from_env();
        timing.set_budget(Duration::from_millis(1));
        let painted = |timing: &mut Timing, node: u64| {
            timing.painted(Nid(node), &Painted::default());
        };
        timing.begin();
        painted(&mut timing, 1);
        painted(&mut timing, 2);
        spin(Duration::from_millis(3));
        let (_, line) = timing.end().expect("a slow turn is reported");
        assert!(line.contains(" painted=2 "), "{line}");
        assert!(line.contains(" first_paints=2 "), "{line}");
        timing.begin();
        painted(&mut timing, 1);
        painted(&mut timing, 3);
        spin(Duration::from_millis(3));
        let (_, line) = timing.end().expect("a slow turn is reported");
        assert!(line.contains(" first_paints=1 "), "{line}");
    }

    #[test]
    fn a_write_is_judged_by_its_own_budget_and_not_by_the_turns() {
        let mut timing = Timing::from_env();
        timing.set_budget(Duration::from_millis(5));
        timing.begin();
        let node = Nid(1);
        // 12 ms of CPU in a write of one million pixels is over 7 ms: a slow write, and the turn's own CPU time is not. The
        // write is charged what the spin really took: on a loaded virtual machine the thread's CPU clock can jump past the
        // 12 ms in one step, and a write charged a flat 12 ms would leave the rest to the turn.
        let before = thread_cpu();
        spin(Duration::from_millis(12));
        let spent = thread_cpu().saturating_sub(before);
        timing.painted(
            node,
            &Painted {
                write: spent,
                write_cpu: spent,
                pixels: 1_000_000,
                picture: 1_000_000,
                ..Painted::default()
            },
        );
        let (over, _) = timing.end().expect("reported");
        assert_eq!(over, Over::Write);
    }
}
