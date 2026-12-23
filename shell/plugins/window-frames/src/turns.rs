//! What each callback of the plugin costs the plugin thread, judged as the shell's host judges a turn.
//!
//! Every native plugin's callbacks run on one thread, so a callback that takes long delays every other plugin and the compositor's
//! frames behind them (`design/shell.md`, "Native plugins"). The frames of this plugin do not run on the host's turn loop: they
//! answer the compositor's events (a window came, its title changed, the pointer entered a button), so each outermost callback
//! is a turn here, timed on the thread's CPU time with the picture writes counted apart.
//!
//! - A turn over the budget ([`bingux_shell_host::timing::BUDGET`], or `BINGUX_SHELL_TURN_BUDGET_MS`) is logged as a warning
//!   starting `shell: slow turn`, as the host logs it; the session tests fail on one.
//! - A picture write over [`WRITE_MS_PER_MPX`] for each million pixels (and 1 ms over) is logged as `shell: slow write`.
//! - With `BINGUX_SHELL_TIMING=1` every turn that painted or wrote a picture is logged at info level as `window-frames-turn` and a
//!   `key=value` list.

use std::cell::Cell;
use std::time::{Duration, Instant};

use bingux_shell_host::timing::{BUDGET, WRITE_MS_PER_MPX, thread_cpu};

/// Where a turn's line goes: `true` for a warning.
pub type Log = Box<dyn Fn(bool, &str)>;

pub struct Turns {
    budget: Duration,
    every: bool,
    log: Log,
    depth: Cell<u32>,
    write_cpu: Cell<Duration>,
    pixels: Cell<u64>,
    pictures: Cell<u32>,
    painted: Cell<u32>,
}

impl Turns {
    /// Reads `BINGUX_SHELL_TIMING` and `BINGUX_SHELL_TURN_BUDGET_MS` as the host does.
    pub fn from_env(log: Log) -> Self {
        let every = matches!(
            std::env::var("BINGUX_SHELL_TIMING").as_deref(),
            Ok("1" | "true" | "all")
        );
        let budget = std::env::var("BINGUX_SHELL_TURN_BUDGET_MS")
            .ok()
            .and_then(|text| text.parse::<f64>().ok())
            .filter(|ms| *ms > 0.0)
            .map_or(BUDGET, |ms| Duration::from_secs_f64(ms / 1000.0));
        Self::new(budget, every, log)
    }

    pub fn new(budget: Duration, every: bool, log: Log) -> Self {
        Self {
            budget,
            every,
            log,
            depth: Cell::new(0),
            write_cpu: Cell::new(Duration::ZERO),
            pixels: Cell::new(0),
            pictures: Cell::new(0),
            painted: Cell::new(0),
        }
    }

    /// Runs `body` as a turn named `what`, or as part of the turn it is called inside.
    pub fn run<R>(&self, what: &str, body: impl FnOnce() -> R) -> R {
        if self.depth.get() > 0 {
            return body();
        }
        self.depth.set(1);
        self.write_cpu.set(Duration::ZERO);
        self.pixels.set(0);
        self.pictures.set(0);
        self.painted.set(0);
        let (started, cpu_started) = (Instant::now(), thread_cpu());
        let result = body();
        let cpu = thread_cpu().saturating_sub(cpu_started);
        let wall = started.elapsed();
        self.depth.set(0);
        self.report(what, cpu, wall);
        result
    }

    /// Times the write of a picture of `pixels` pixels.
    pub fn write<R>(&self, pixels: u64, body: impl FnOnce() -> R) -> R {
        let began = thread_cpu();
        let result = body();
        self.write_cpu
            .set(self.write_cpu.get() + thread_cpu().saturating_sub(began));
        self.pixels.set(self.pixels.get() + pixels);
        self.pictures.set(self.pictures.get() + 1);
        result
    }

    /// A picture was drawn (not found drawn) in this turn.
    pub fn painted(&self) {
        self.painted.set(self.painted.get() + 1);
    }

    fn report(&self, what: &str, cpu: Duration, wall: Duration) {
        let write = self.write_cpu.get();
        let paint = cpu.saturating_sub(write);
        let allowed = Duration::from_secs_f64(
            (WRITE_MS_PER_MPX * self.pixels.get() as f64 / 1e6 + 1.0) / 1000.0,
        );
        let line = format!(
            "turn={what} total_us={} cpu_us={} paint_cpu_us={} write_cpu_us={} pictures={} pixels={} painted={}",
            wall.as_micros(),
            cpu.as_micros(),
            paint.as_micros(),
            write.as_micros(),
            self.pictures.get(),
            self.pixels.get(),
            self.painted.get(),
        );
        if paint > self.budget {
            (self.log)(
                true,
                &format!(
                    "shell: slow turn (budget {} us of cpu, writes apart): window-frames {line}",
                    self.budget.as_micros()
                ),
            );
        } else if write > allowed {
            (self.log)(
                true,
                &format!(
                    "shell: slow write ({WRITE_MS_PER_MPX} ms of cpu for each million pixels at most): window-frames {line}"
                ),
            );
        } else if self.every && (self.pictures.get() > 0 || self.painted.get() > 0) {
            (self.log)(false, &format!("window-frames-turn {line}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    type Lines = Rc<RefCell<Vec<(bool, String)>>>;

    fn turns(budget: Duration) -> (Turns, Lines) {
        let lines = Rc::new(RefCell::new(Vec::new()));
        let sink = Rc::clone(&lines);
        (
            Turns::new(
                budget,
                true,
                Box::new(move |warn, line| sink.borrow_mut().push((warn, line.to_owned()))),
            ),
            lines,
        )
    }

    fn burn(cpu: Duration) {
        let until = thread_cpu() + cpu;
        while thread_cpu() < until {
            std::hint::black_box(0u64.wrapping_add(1));
        }
    }

    #[test]
    fn a_turn_over_its_budget_is_a_slow_turn_and_the_picture_writes_do_not_count() {
        let (turns, lines) = turns(Duration::from_millis(5));
        turns.run("sync", || {
            turns.write(1000, || burn(Duration::from_millis(8)))
        });
        let seen = lines.borrow();
        assert!(
            seen.iter()
                .all(|(_, line)| !line.starts_with("shell: slow turn")),
            "8 ms of writing is not painting: {seen:?}"
        );
        drop(seen);
        turns.run("sync", || burn(Duration::from_millis(8)));
        let seen = lines.borrow();
        let slow = seen
            .iter()
            .find(|(warn, line)| *warn && line.starts_with("shell: slow turn (budget 5000 us"));
        assert!(slow.is_some(), "8 ms of painting is a slow turn: {seen:?}");
    }

    #[test]
    fn a_nested_callback_is_part_of_the_turn_it_runs_in() {
        let (turns, lines) = turns(Duration::from_millis(5));
        turns.run("outer", || {
            turns.run("inner", || turns.write(10, || ()));
            turns.write(10, || ());
        });
        let seen = lines.borrow();
        assert_eq!(seen.len(), 1, "one turn, one line: {seen:?}");
        assert!(
            seen[0].1.contains("turn=outer") && seen[0].1.contains("pictures=2"),
            "{seen:?}"
        );
    }
}
