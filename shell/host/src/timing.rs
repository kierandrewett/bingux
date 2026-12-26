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
//! the log alone.
//!
//! - A turn whose CPU time, not counting the picture writes, passes the budget ([`BUDGET`], or `BINGUX_SHELL_TURN_BUDGET_MS`) is
//!   logged as a warning starting `shell: slow turn`, always. The session tests fail on one.
//! - A picture write is a copy of the whole picture, so it has a budget of its own, in time for each million pixels
//!   ([`WRITE_MS_PER_MPX`]); a turn that writes more than that is logged as `shell: slow write`. The session tests fail on one.
//! - With `BINGUX_SHELL_TIMING=1` every turn that painted or took 0.3 ms of CPU time, and the first picture of each node, is logged at info level as
//!   `shell-turn ...` and `shell-first-paint ...`, one `key=value` list a line, for `tests/desktop/shell-turns.py`.

use std::collections::BTreeSet;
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
    /// Each kind of request served this turn: its time and how many.
    requests: Vec<(&'static str, Duration, usize)>,
}

/// The shell's timer.
#[derive(Debug)]
pub struct Timing {
    mode: Mode,
    budget: Duration,
    write_ms_per_mpx: f64,
    turn: Option<(Instant, Duration)>,
    /// The thread's switches and run-queue wait since the turn began.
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
            turn: None,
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
        // Read before the turn's own clocks start, so that reading the counts is not part of the turn.
        self.meter = Some(Meter::start());
        self.turn = Some((Instant::now(), thread_cpu()));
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
        (self.mode == Mode::Every && self.seen.insert(node)).then_some(FirstPaint {
            render: parts.render,
            write: parts.write,
            stages: parts.stages,
            pixels: parts.pixels,
        })
    }

    /// Marks the end of a turn: the line to log and what it is over (`Over::Nothing` for a turn that is only worth a line in
    /// `Every` mode), or `None` for a turn that is not worth one.
    pub fn end(&mut self) -> Option<(Over, String)> {
        let (started, cpu_started) = self.turn.take()?;
        let meter = self.meter.take();
        let wall = started.elapsed();
        let cpu = thread_cpu().saturating_sub(cpu_started);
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
            "total_us={} cpu_us={} render_us={} layout_us={} paint_us={} compare_us={} write_us={} write_cpu_us={} stage_us={} stage_calls={} events_us={} reconcile_us={} deadlines_us={} requests_us={} tick_us={} build_us={} apply_us={} fonts_us={} measure_us={} tasks_us={} input_us={} access_us={} root_globals_us={} root_fonts_us={} root_pump_us={} other_us={}{}{} painted={} pixels={}",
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
        );
        // How the thread spent the turn besides its CPU time, so that a line can be told from the log alone: a stall of the machine is
        // charged to the CPU time and leaves no wait (`docs/desktop-testing.md`, "The turn budget").
        let line = match meter {
            Some(meter) => format!("{line} {}", meter.spent().turn_fields()),
            None => line,
        };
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
        self.turn
            .map_or(Duration::ZERO, |(_, cpu)| thread_cpu().saturating_sub(cpu))
    }

    /// The budget.
    pub fn budget(&self) -> Duration {
        self.budget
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

/// A callback that holds the plugin thread for this long in wall time is logged, whatever it spent its CPU time on: the thread
/// serves every plugin of the compositor, and Gnoblin strikes a callback at 2 s.
pub const SLOW_CALLBACK: Duration = Duration::from_millis(100);

/// How long the calling thread has waited runnable for a CPU so far: the second field of its `schedstat`, in nanoseconds.
fn runnable_wait() -> Duration {
    std::fs::read_to_string("/proc/thread-self/schedstat")
        .ok()
        .and_then(|text| text.split_whitespace().nth(1)?.parse::<u64>().ok())
        .map_or(Duration::ZERO, Duration::from_nanos)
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
    /// The counts of the calling thread now: `voluntary_ctxt_switches` and `nonvoluntary_ctxt_switches` of its `status`, and the
    /// `majflt` of its `stat`. Zero where the files cannot be read.
    fn now() -> Self {
        let field = |text: &str, name: &str| {
            text.lines()
                .find_map(|line| {
                    line.strip_prefix(name)?
                        .trim_start_matches(':')
                        .trim()
                        .parse::<u64>()
                        .ok()
                })
                .unwrap_or(0)
        };
        let status = std::fs::read_to_string("/proc/thread-self/status").unwrap_or_default();
        Self {
            voluntary_switches: field(&status, "voluntary_ctxt_switches"),
            forced_switches: field(&status, "nonvoluntary_ctxt_switches"),
            major_faults: std::fs::read_to_string("/proc/thread-self/stat")
                .ok()
                .as_deref()
                .and_then(major_faults_of)
                .unwrap_or(0),
        }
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

/// The `majflt` of a `/proc/<pid>/task/<tid>/stat` text: the tenth field after the command's closing parenthesis.
fn major_faults_of(stat: &str) -> Option<u64> {
    stat.rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(9)?
        .parse()
        .ok()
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
    runnable_wait: Duration,
    counts: Counts,
}

/// What a [`Meter`] saw.
#[derive(Clone, Copy, Debug)]
pub struct Spent {
    /// Wall time.
    pub wall: Duration,
    /// The thread's CPU time.
    pub cpu: Duration,
    /// Time the thread was runnable but had no CPU: the run queue.
    pub runnable_wait: Duration,
    counts: Counts,
}

impl Meter {
    /// Starts counting at this thread, now.
    pub fn start() -> Self {
        Self {
            wall: Instant::now(),
            cpu: thread_cpu(),
            runnable_wait: runnable_wait(),
            counts: Counts::now(),
        }
    }

    /// The wall time since [`Meter::start`].
    pub fn wall(&self) -> Duration {
        self.wall.elapsed()
    }

    /// What has passed since [`Meter::start`].
    pub fn spent(&self) -> Spent {
        Spent {
            wall: self.wall.elapsed(),
            cpu: thread_cpu().saturating_sub(self.cpu),
            runnable_wait: runnable_wait().saturating_sub(self.runnable_wait),
            counts: Counts::now().since(self.counts),
        }
    }
}

impl Spent {
    /// The part of the wall time spent neither on a CPU nor waiting for one: asleep, blocked on something.
    pub fn asleep(&self) -> Duration {
        self.wall
            .saturating_sub(self.cpu)
            .saturating_sub(self.runnable_wait)
    }

    /// How often the thread gave up its CPU of its own accord during the stretch. Zero with an `asleep` time of tens of
    /// milliseconds means the thread never blocked: the time went to the machine, not to a wait in the code.
    pub fn voluntary_switches(&self) -> u64 {
        self.counts.voluntary_switches
    }

    /// The fields that tell the line of a slow turn from a stall of the machine (`runnable_wait_us`, `voluntary_switches`,
    /// `forced_switches`), for a line that has the turn's own wall and CPU time already.
    pub fn turn_fields(&self) -> String {
        format!(
            "runnable_wait_us={} voluntary_switches={} forced_switches={}",
            self.runnable_wait.as_micros(),
            self.counts.voluntary_switches,
            self.counts.forced_switches,
        )
    }

    /// `key=value` fields for a log line.
    pub fn line(&self) -> String {
        format!(
            "wall_us={} cpu_us={} runnable_wait_us={} asleep_us={} voluntary_switches={} forced_switches={} major_faults={}",
            self.wall.as_micros(),
            self.cpu.as_micros(),
            self.runnable_wait.as_micros(),
            self.asleep().as_micros(),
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
            slept.voluntary_switches() >= 1,
            "a sleep gives up the CPU: {}",
            slept.line()
        );
        assert!(
            slept.asleep() >= Duration::from_millis(20),
            "{}",
            slept.line()
        );

        let meter = Meter::start();
        spin(Duration::from_millis(30));
        let spun = meter.spent();
        assert_eq!(
            spun.voluntary_switches(),
            0,
            "a thread that only computes never blocks: {}",
            spun.line()
        );
        assert!(
            spun.line().contains(" voluntary_switches=0 "),
            "{}",
            spun.line()
        );
    }

    #[test]
    fn the_major_faults_are_read_after_the_commands_closing_parenthesis() {
        // The command may hold spaces and parentheses; the fields that follow it are counted from its last one.
        assert_eq!(
            major_faults_of("42 (a (b) c) S 1 1 1 0 -1 4194560 100 0 7 0 5"),
            Some(7)
        );
        assert_eq!(major_faults_of("42 (short) S 1"), None);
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
