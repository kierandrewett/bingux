//! When the compositor shows frames, so that a picture is made to be shown by one.
//!
//! A plugin that paints on a timer of its own is out of step with the screen: a timer of 17 ms against a refresh of 16.7 ms puts a
//! picture in the middle of one refresh now and at the start of the next a moment later, and about every twelfth refresh has no new
//! picture at all, which is seen as a stutter of the motion. [`Pace`] holds what the compositor said of its last presented frame
//! (when it reached the screen, and the refresh period) and [`Pace::align`] moves the time of a frame the host was going to paint
//! anyway to the start of a refresh: just after the compositor has shown a frame, with a whole refresh before the next to paint in.
//!
//! The compositor tells it from a frame hook (`GnoblinStage::new`); the hook only stores two numbers, and runs only for frames the
//! compositor draws, so an idle desktop costs nothing. With no frame heard in [`STALE`], or on an output whose mode states no
//! refresh (a headless one), nothing is moved: the host paces itself as it did.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

thread_local! {
    /// The refresh period the shell of this plugin thread last heard, for the contents that animate on it.
    static REFRESH: Cell<Option<Duration>> = const { Cell::new(None) };
}

/// Records the refresh period for [`thread_refresh`]; the shell calls it each turn.
pub fn set_thread_refresh(refresh: Option<Duration>) {
    REFRESH.set(refresh);
}

/// The refresh period the shell of this thread last heard, or `None` when the compositor has said none lately (an idle desktop,
/// an output whose mode states no refresh).
pub fn thread_refresh() -> Option<Duration> {
    REFRESH.get()
}

/// How long after the last presented frame the phase is still trusted: the display's clock and the monotonic clock drift apart by
/// about 50 microseconds a second, and the period the mode states is a little off the real one.
const STALE: Duration = Duration::from_secs(2);

/// What the compositor said of its frames, shared between the compositor thread (which writes it) and the plugin thread.
#[derive(Debug, Default)]
pub struct Pace {
    /// `CLOCK_MONOTONIC` nanoseconds of the last presented frame; 0 before the first.
    presented_ns: AtomicU64,
    /// The refresh period in nanoseconds; 0 when the mode states none.
    refresh_ns: AtomicU64,
}

/// `CLOCK_MONOTONIC` in nanoseconds.
pub fn mono_ns() -> u64 {
    let now = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    now.tv_sec.unsigned_abs() * 1_000_000_000 + now.tv_nsec.unsigned_abs()
}

impl Pace {
    /// Records a presented frame: when it reached the screen and the refresh period (0 when the mode states none).
    pub fn note(&self, presented_ns: u64, refresh_ns: u64) {
        self.refresh_ns.store(refresh_ns, Ordering::Relaxed);
        self.presented_ns.store(presented_ns, Ordering::Release);
    }

    /// The refresh period, when a frame presented within [`STALE`] said one.
    pub fn refresh(&self) -> Option<Duration> {
        self.fresh(mono_ns())
            .map(|(_, refresh)| Duration::from_nanos(refresh))
    }

    fn fresh(&self, now_ns: u64) -> Option<(u64, u64)> {
        let presented = self.presented_ns.load(Ordering::Acquire);
        let refresh = self.refresh_ns.load(Ordering::Relaxed);
        (refresh > 0
            && presented > 0
            && now_ns.saturating_sub(presented) <= STALE.as_nanos() as u64)
            .then_some((presented, refresh))
    }

    /// `at`, moved to the next start of a refresh at or after it, or `at` when the phase is not known. `now` is the instant of the
    /// call.
    pub fn align(&self, at: Instant, now: Instant) -> Instant {
        let now_ns = mono_ns();
        let Some((presented, refresh)) = self.fresh(now_ns) else {
            return at;
        };
        let wait = at.saturating_duration_since(now).as_nanos() as u64;
        let aligned = align_ns(presented, refresh, now_ns + wait);
        now + Duration::from_nanos(aligned - now_ns)
    }
}

/// How long after a presentation a frame is painted: a little, so that the compositor has taken up its own work for the refresh
/// that just began, and the most of the period is left to paint in.
fn lead(refresh: u64) -> u64 {
    refresh / 8
}

/// The first `presented + k * refresh + lead` (a whole `k`, 0 or more) that is not before `at`: all in nanoseconds of one clock.
pub fn align_ns(presented: u64, refresh: u64, at: u64) -> u64 {
    let first = presented + lead(refresh);
    if at <= first {
        return first;
    }
    let periods = (at - first).div_ceil(refresh);
    first + periods * refresh
}

#[cfg(test)]
mod tests {
    use super::*;

    const REFRESH: u64 = 16_666_667;

    #[test]
    fn a_time_before_the_first_slot_waits_for_it() {
        assert_eq!(
            align_ns(1_000_000_000, REFRESH, 900_000_000),
            1_000_000_000 + REFRESH / 8
        );
    }

    #[test]
    fn a_time_on_a_slot_stays_and_one_after_it_goes_to_the_next() {
        let first = 1_000_000_000 + REFRESH / 8;
        assert_eq!(align_ns(1_000_000_000, REFRESH, first), first);
        assert_eq!(align_ns(1_000_000_000, REFRESH, first + 1), first + REFRESH);
        assert_eq!(
            align_ns(1_000_000_000, REFRESH, first + 5 * REFRESH - 1),
            first + 5 * REFRESH
        );
    }

    #[test]
    fn frames_wanted_three_quarters_of_a_period_apart_come_one_period_apart() {
        // A content that wants a frame 3/4 of a refresh after the start of the last one (`EmbedRoot::set_frame_interval`) paints
        // at every refresh: its time falls between two slots and goes to the later, however late in the slot it began.
        let mut at = 1_000_000_000 + REFRESH / 8;
        let mut painted = vec![at];
        for late in [0, 100_000, 1_500_000, 3_000_000]
            .into_iter()
            .cycle()
            .take(60)
        {
            let began = at + late;
            at = align_ns(1_000_000_000, REFRESH, began + REFRESH * 3 / 4);
            painted.push(at);
        }
        assert!(painted.windows(2).all(|pair| pair[1] - pair[0] == REFRESH));
    }

    #[test]
    fn nothing_moves_without_a_refresh_or_with_a_stale_frame() {
        let pace = Pace::default();
        let now = Instant::now();
        let at = now + Duration::from_millis(5);
        assert_eq!(pace.align(at, now), at, "no frame has been heard");
        pace.note(mono_ns(), 0);
        assert_eq!(pace.align(at, now), at, "the mode states no refresh");
        pace.note(mono_ns().saturating_sub(5_000_000_000), REFRESH);
        assert_eq!(pace.align(at, now), at, "the frame is old");
        assert_eq!(pace.refresh(), None);
    }

    #[test]
    fn a_fresh_frame_moves_the_time_to_a_slot_at_most_a_period_later() {
        let pace = Pace::default();
        pace.note(mono_ns(), REFRESH);
        let now = Instant::now();
        let at = now + Duration::from_millis(3);
        let aligned = pace.align(at, now);
        assert!(aligned >= at);
        assert!(aligned - at <= Duration::from_nanos(REFRESH));
        assert_eq!(pace.refresh(), Some(Duration::from_nanos(REFRESH)));
    }
}
