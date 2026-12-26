//! What each callback of the plugin costs the plugin thread, judged as the shell's host judges a turn.
//!
//! Every native plugin's callbacks run on one thread, so a callback that takes long delays every other plugin and the compositor's
//! frames behind them (`design/shell.md`, "Native plugins"). The frame code of this plugin that does not run on the host's turn
//! loop answers the compositor's events (a window came, its title changed, the pointer pressed a handle or the bar), so each
//! outermost callback is a turn here, timed on the thread's CPU time.
//!
//! - A turn over the budget ([`bingux_shell_host::timing::BUDGET`], or `BINGUX_SHELL_TURN_BUDGET_MS`) is logged as a warning
//!   starting `shell: slow turn`, as the host logs it; the session tests fail on one.
//! - With `BINGUX_SHELL_TIMING=1` every turn is logged at info level as `window-frames-turn` and a `key=value` list.
//!
//! The pictures of the bars are not painted in these turns: the shell host paints each bar's root in its own turn, with its own
//! budget and its own `shell-turn` lines.

use std::cell::Cell;
use std::time::{Duration, Instant};

use bingux_shell_host::timing::{BUDGET, Meter, thread_cpu};

/// Where a turn's line goes: `true` for a warning.
pub type Log = Box<dyn Fn(bool, &str)>;

pub struct Turns {
    budget: Duration,
    every: bool,
    log: Log,
    depth: Cell<u32>,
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
        }
    }

    /// Runs `body` as a turn named `what`, or as part of the turn it is called inside.
    pub fn run<R>(&self, what: &str, body: impl FnOnce() -> R) -> R {
        if self.depth.get() > 0 {
            return body();
        }
        self.depth.set(1);
        let meter = Meter::start();
        let (started, cpu_started) = (Instant::now(), thread_cpu());
        let result = body();
        let cpu = thread_cpu().saturating_sub(cpu_started);
        let wall = started.elapsed();
        self.depth.set(0);
        self.report(what, cpu, wall, &meter);
        result
    }

    fn report(&self, what: &str, cpu: Duration, wall: Duration, meter: &Meter) {
        let line = format!(
            "turn={what} total_us={} cpu_us={}",
            wall.as_micros(),
            cpu.as_micros(),
        );
        if cpu > self.budget {
            // The thread's run-queue wait and switches tell the turn from a stall of the machine (`bingux_shell_host::timing`).
            (self.log)(
                true,
                &format!(
                    "shell: slow turn (budget {} us of cpu): window-frames {line} {}",
                    self.budget.as_micros(),
                    meter.spent().turn_fields()
                ),
            );
        } else if self.every {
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
    fn a_turn_over_its_budget_is_a_slow_turn() {
        let (turns, lines) = turns(Duration::from_millis(5));
        turns.run("sync", || burn(Duration::from_millis(8)));
        let seen = lines.borrow();
        let slow = seen
            .iter()
            .find(|(warn, line)| *warn && line.starts_with("shell: slow turn (budget 5000 us"));
        assert!(slow.is_some(), "8 ms is a slow turn: {seen:?}");
    }

    #[test]
    fn a_nested_callback_is_part_of_the_turn_it_runs_in() {
        let (turns, lines) = turns(Duration::from_millis(5));
        turns.run("outer", || {
            turns.run("inner", || ());
        });
        let seen = lines.borrow();
        assert_eq!(seen.len(), 1, "one turn, one line: {seen:?}");
        assert!(seen[0].1.contains("turn=outer"), "{seen:?}");
    }
}
