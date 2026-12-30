//! What the turn meter costs the plugin thread, in nanoseconds for each call: the work every turn does in production
//! (`bingux_shell_host::timing::Meter`).
//!
//! ```text
//! cargo test --release -p bingux-shell-host --test meter_cost -- --ignored --nocapture
//! ```
//!
//! Ignored by default, since a number on a shared machine is a report and not a verdict. `clocks` is what a turn paid before the meter
//! read any scheduler figure (the wall clock and the thread's CPU clock); `start` is a turn's start; `start and end` is a turn that is
//! not worth a line; `start and line` is one that is.

use std::hint::black_box;
use std::time::Instant;

use bingux_shell_host::timing::{Meter, thread_cpu};

const CALLS: u32 = 100_000;
const SAMPLES: usize = 9;

/// The median and the best of several samples of `work`, in nanoseconds for each call.
fn per_call(mut work: impl FnMut()) -> (f64, f64) {
    for _ in 0..2_000 {
        work();
    }
    let mut samples: Vec<f64> = (0..SAMPLES)
        .map(|_| {
            let started = Instant::now();
            for _ in 0..CALLS {
                work();
            }
            started.elapsed().as_nanos() as f64 / f64::from(CALLS)
        })
        .collect();
    samples.sort_by(f64::total_cmp);
    (samples[SAMPLES / 2], samples[0])
}

#[test]
#[ignore = "a measurement, not a check"]
fn the_cost_of_a_turns_meter() {
    let report = |name: &str, (median, best): (f64, f64)| {
        println!("meter-cost {name}: median {median:.0} ns, best {best:.0} ns");
    };
    report(
        "clocks (wall and thread CPU)",
        per_call(|| {
            black_box((Instant::now(), thread_cpu()));
        }),
    );
    report(
        "start",
        per_call(|| {
            black_box(Meter::start());
        }),
    );
    report(
        "start and end, no line",
        per_call(|| {
            let meter = Meter::start();
            black_box((meter.wall(), thread_cpu()));
        }),
    );
    report(
        "start and line",
        per_call(|| {
            let meter = Meter::start();
            black_box(meter.spent().turn_fields());
        }),
    );
}
