//! A value made once for the process that no thread waits for another to make.
//!
//! A `OnceLock` or a `LazyLock` makes a second thread that asks for the value while the first is still making it wait until the
//! first is done. The shell warms what its first root needs (fontconfig, the font files, the localiser) on a thread of its own so
//! the plugin thread does not spend it, and the plugin thread is the one thread that may never wait: it serves every plugin of the
//! compositor, and under load the warm-up thread can be a long time in a subprocess or a file read. A [`Computed`] lets the
//! second thread make the value too: the first to finish publishes it and the other's copy is dropped. Work is repeated only in
//! that race, which is what a wait would have cost at least.

use std::sync::{LazyLock, OnceLock};
use std::time::Duration;

/// See the module's documentation.
pub(crate) struct Computed<T>(OnceLock<T>);

impl<T> Computed<T> {
    pub(crate) const fn new() -> Self {
        Self(OnceLock::new())
    }

    /// The value, if some thread has finished making it. Never waits.
    #[cfg(feature = "embed")]
    pub(crate) fn get(&self) -> Option<&T> {
        self.0.get()
    }

    /// The value, made by `make` here when no thread has finished making it. Never waits for another thread: when both made
    /// it, the one that finished first stands.
    pub(crate) fn get_or_compute(&self, make: impl FnOnce() -> T) -> &T {
        if let Some(value) = self.0.get() {
            return value;
        }
        let made = make();
        // Losing the race is fine: the winner's value is the one every thread sees.
        let _ = self.0.set(made);
        self.0
            .get()
            .expect("the value was set by this thread or another")
    }
}

thread_local! {
    static WARMING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Marks the calling thread as the warm-up thread for as long as the returned guard lives: [`diagnostic_pause`] pauses only there.
#[cfg(feature = "embed")]
pub(crate) fn warming() -> impl Drop {
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            WARMING.with(|warming| warming.set(false));
        }
    }
    WARMING.with(|warming| warming.set(true));
    Guard
}

/// On the warm-up thread, sleeps for `BINGUX_WARM_UP_DELAY_MS` milliseconds when that is set: a diagnostic that makes the slow
/// parts of the warm-up's first stage (reading the font files) as slow as they are when the machine is busy, to see what waits for
/// them. A test of the session sets it to show that the plugin thread, which does that work itself in normal time when it needs
/// it, does not wait for the warm-up thread.
pub(crate) fn diagnostic_pause() {
    static DELAY: LazyLock<Duration> = LazyLock::new(|| delay_from("BINGUX_WARM_UP_DELAY_MS"));
    pause(*DELAY);
}

/// On the warm-up thread, sleeps for `BINGUX_WARM_UP_LATE_DELAY_MS` milliseconds when that is set, between the warm-up's two stages:
/// the second stage (the system fonts and the fonts of other scripts) is as slow as it is on a busy machine, to show that nothing a
/// root needs waits for it.
#[cfg(feature = "embed")]
pub(crate) fn diagnostic_pause_late() {
    static DELAY: LazyLock<Duration> = LazyLock::new(|| delay_from("BINGUX_WARM_UP_LATE_DELAY_MS"));
    pause(*DELAY);
}

fn delay_from(variable: &str) -> Duration {
    std::env::var(variable)
        .ok()
        .and_then(|text| text.parse::<u64>().ok())
        .map_or(Duration::ZERO, Duration::from_millis)
}

fn pause(delay: Duration) {
    if !delay.is_zero() && WARMING.with(std::cell::Cell::get) {
        std::thread::sleep(delay);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::mpsc;
    use std::time::Instant;

    #[test]
    fn a_thread_does_not_wait_for_another_that_is_making_the_value() {
        let value = Arc::new(Computed::<u32>::new());
        let (started, running) = mpsc::channel();
        let (release, held) = mpsc::channel::<()>();
        let slow = {
            let value = Arc::clone(&value);
            std::thread::spawn(move || {
                *value.get_or_compute(|| {
                    started.send(()).expect("the test is listening");
                    held.recv().expect("the test releases it");
                    1
                })
            })
        };
        running.recv().expect("the slow maker started");
        let began = Instant::now();
        assert_eq!(*value.get_or_compute(|| 2), 2, "made here, not waited for");
        assert!(began.elapsed() < Duration::from_millis(500));
        release.send(()).expect("the slow maker is waiting");
        // The value that was published first stands for everyone, the slow maker included.
        assert_eq!(slow.join().expect("the slow maker ends"), 2);
        assert_eq!(value.get(), Some(&2));
    }
}
