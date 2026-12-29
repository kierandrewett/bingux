//! A log of every step of every animation, for measuring how a motion runs (`BINGUX_ANIM_LOG=FILE`).
//!
//! Each step of an animation's clock appends one line to `FILE`:
//!
//! ```text
//! anim mono_us=123456789 pid=4242 tid=4243 run=3 wall_us=16900 counted_us=16000 index_ms=48 finished=0
//! ```
//!
//! `mono_us` is `CLOCK_MONOTONIC`, the clock the compositor stamps the frames it presents with, so a line can be set beside
//! them. `wall_us` is the time since the animation's last step and `counted_us` what the step added to its clock: the two differ
//! where a slow frame was held to the clock's most a step may add. Off (no variable), a step costs one load.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::sync::{LazyLock, Mutex};

use freya::animation::{Tick, set_probe};

static LOG: LazyLock<Option<Mutex<File>>> = LazyLock::new(|| {
    let path = std::env::var_os("BINGUX_ANIM_LOG")?;
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .ok()
        .map(Mutex::new)
});

/// `CLOCK_MONOTONIC` in microseconds.
pub(crate) fn mono_us() -> u64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a valid out-pointer and `CLOCK_MONOTONIC` exists on Linux.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    now.tv_sec as u64 * 1_000_000 + now.tv_nsec as u64 / 1000
}

/// Starts the log when `BINGUX_ANIM_LOG` names a file: every root of a process, a window or a shell plugin, calls it once.
pub(crate) fn install() {
    if LOG.is_some() {
        set_probe(record);
    }
}

fn record(tick: &Tick) {
    let Some(log) = LOG.as_ref() else {
        return;
    };
    // SAFETY: `gettid` takes no arguments and cannot fail.
    let tid = unsafe { libc::gettid() };
    let line = format!(
        "anim mono_us={} pid={} tid={tid} run={} wall_us={} counted_us={} index_ms={} finished={}\n",
        mono_us(),
        std::process::id(),
        tick.run,
        tick.wall.as_micros(),
        tick.counted.as_micros(),
        tick.index,
        u8::from(tick.finished),
    );
    if let Ok(mut file) = log.lock() {
        let _ = file.write_all(line.as_bytes());
    }
}
