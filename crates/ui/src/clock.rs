//! The one clock of the crate.
//!
//! Everything that measures time between its own events (a hover delay, a double-click window, a toast timeout, an
//! animation step, a type-ahead reset) reads [`now`] and [`elapsed`], never `Instant::now()` or `Instant::elapsed()`.
//! In an app they are the real clock. A test that drives an app through [`crate::snapshot::Snapshot`] gets a clock
//! that stands still until the harness moves it by exactly one 16 ms step, so a 500 ms rest takes 32 steps and no
//! sleep, and the answer is the same on an idle machine as on a loaded one. Freya's timers and animation steps read the
//! same clock (`freya_core::clock`, the vendored copy; see `vendor/README.md`).
//!
//! [`real_now`] is for what must stay real: a cost measured for a person (a frame's render time), and time spent on
//! another thread, which a test clock does not move. `scripts/ui-lint.py` fails on `Instant::now()` anywhere else in
//! this crate.

pub use freya_core::clock::{elapsed, now, real_now};

/// How long ago `since` was on the real clock, for an instant from [`real_now`].
pub fn real_elapsed(since: std::time::Instant) -> std::time::Duration {
    real_now().saturating_duration_since(since)
}

#[cfg(feature = "testing")]
pub use freya_core::clock::test::{Installed, active, advance, install, pending_timers};

#[cfg(all(test, feature = "testing"))]
mod tests {
    use std::future::Future;
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};
    use std::time::Duration;

    use super::*;

    fn poll_once(future: &mut std::pin::Pin<&mut impl Future<Output = ()>>) -> Poll<()> {
        future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
    }

    #[test]
    fn the_test_clock_stands_still_until_it_is_moved() {
        let clock = install();
        let first = now();
        assert_eq!(now(), first, "nothing moves it");
        advance(Duration::from_millis(16));
        assert_eq!(now() - first, Duration::from_millis(16));
        assert_eq!(elapsed(first), Duration::from_millis(16));
        drop(clock);
        assert!(!active(), "the guard takes it away");
    }

    #[test]
    fn installs_nest() {
        let outer = install();
        let inner = install();
        drop(inner);
        assert!(active(), "one guard is still held");
        drop(outer);
        assert!(!active());
    }

    #[test]
    fn a_timer_fires_when_the_clock_has_passed_its_deadline_and_not_before() {
        let _clock = install();
        let mut timer = pin!(freya_core::prelude::timer(Duration::from_millis(500)));
        assert_eq!(poll_once(&mut timer), Poll::Pending);
        assert_eq!(pending_timers(), 1);
        advance(Duration::from_millis(496));
        assert_eq!(poll_once(&mut timer), Poll::Pending, "496 ms is not 500");
        advance(Duration::from_millis(4));
        assert_eq!(poll_once(&mut timer), Poll::Ready(()));
        assert_eq!(pending_timers(), 0);
    }

    #[test]
    fn a_timer_dropped_before_its_time_leaves_nothing_behind() {
        let _clock = install();
        {
            let mut timer = pin!(freya_core::prelude::timer(Duration::from_secs(1)));
            assert_eq!(poll_once(&mut timer), Poll::Pending);
            assert_eq!(pending_timers(), 1);
        }
        advance(Duration::from_secs(2));
        assert_eq!(pending_timers(), 0, "the stale entry went at the next move");
    }

    #[test]
    fn the_real_clock_is_the_real_clock() {
        let before = real_now();
        let read = now();
        let after = real_now();
        assert!(before <= read && read <= after, "no test clock, no offset");
        assert!(real_elapsed(before) <= Duration::from_secs(60));
    }
}
