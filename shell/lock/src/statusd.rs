//! The status daemon's metrics feed on the lock screen (`Metrics.qml`).
//!
//! The bar's system monitor pill and its keyboard layout selector read the same stream, `bingux-statusd`'s JSON lines on
//! `$XDG_RUNTIME_DIR/bingux/metrics-v1.sock`. `bingux-statusd-client` checks and reads it, with nothing of the plugin host in it
//! (the lock is a program of its own); this module runs its worker on a thread and posts each message to the program.

use std::time::{SystemTime, UNIX_EPOCH};

use bingux_statusd_client::feed;
use bingux_statusd_client::monitor::{DEFAULT_MONITORS, Monitor};
use bingux_statusd_client::preferences;
use bingux_statusd_client::record::Detail;
use bingux_ui::session_lock::Poster;

use crate::app::Msg;

/// How often the end of the graphs moves while the feed is quiet (`SystemMetrics.qml`: a two-second timer).
pub const TICK: std::time::Duration = std::time::Duration::from_secs(2);

/// Now, in milliseconds since the epoch: the clock of the history.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(0))
}

/// Reads the feed on a thread of its own and posts every message of it. The thread ends when the program does.
pub fn listen(poster: Poster<Msg>) {
    let runtime = std::env::var("XDG_RUNTIME_DIR").ok();
    let Some(path) = feed::socket_path(runtime.as_deref()) else {
        return;
    };
    let _ = std::thread::Builder::new()
        .name("lock-statusd".to_owned())
        .spawn(move || {
            // The lock draws the readings and the layouts: the daemon's hardware and process lists are not kept in it.
            feed::run(&path, Detail::Readings, |message| {
                poster.post(Msg::Statusd(message))
            })
        });
}

/// The monitors the pill shows: the choices of `~/.config/bingux/monitors.ini`, which the bar of the desktop keeps, or the
/// processor and the memory (`SystemMetrics.qml`: `Settings`).
pub fn monitors() -> Vec<Monitor> {
    let Some(home) = std::env::var("HOME").ok().filter(|home| !home.is_empty()) else {
        return DEFAULT_MONITORS.to_vec();
    };
    preferences::load(&preferences::location(&home))
}
