use std::{
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU32, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use tracing::info;

use crate::prelude::consume_root_context;

/// Bingux patch: the clock reads real time (`REAL`) or, for a test, a time that only moves when [`AnimationClock::advance`] says so.
const REAL: u64 = u64::MAX;

struct Inner {
    speed: AtomicU32,
    /// Nanoseconds on the manual clock, or [`REAL`].
    manual: AtomicU64,
}

#[derive(Clone)]
pub struct AnimationClock(Arc<Inner>);

impl Default for AnimationClock {
    fn default() -> Self {
        Self::new()
    }
}

impl AnimationClock {
    pub const DEFAULT_SPEED: f32 = 1.0;
    pub const MIN_SPEED: f32 = 0.05;
    pub const MAX_SPEED: f32 = 5.0;
    pub const DISABLED_SPEED: f32 = 999_999_999.0;

    #[track_caller]
    pub fn get() -> Self {
        consume_root_context()
    }

    pub fn new() -> Self {
        Self(Arc::new(Inner {
            speed: AtomicU32::new(Self::DEFAULT_SPEED.to_bits()),
            manual: AtomicU64::new(REAL),
        }))
    }

    pub fn speed(&self) -> f32 {
        let bits = self.0.speed.load(Ordering::Relaxed);
        (f32::from_bits(bits) * 100.0).round() / 100.0
    }

    pub fn enable(&self) {
        self.0
            .speed
            .store(Self::DEFAULT_SPEED.to_bits(), Ordering::Relaxed);
        info!("Animation clock speed enabled");
    }

    pub fn disable(&self) {
        self.0
            .speed
            .store(Self::DISABLED_SPEED.to_bits(), Ordering::Relaxed);
        info!("Animation clock speed disabled");
    }

    pub fn set_speed(&self, speed: f32) {
        let speed = speed.clamp(Self::MIN_SPEED, Self::MAX_SPEED);
        self.0.speed.store(speed.to_bits(), Ordering::Relaxed);
        info!("Animation clock speed changed to {:.2}x", speed);
    }

    pub fn correct_elapsed_duration(&self, elapsed: Duration) -> Duration {
        let scaled_secs = elapsed.as_secs_f32() * self.speed();
        Duration::from_secs_f32(scaled_secs)
    }

    /// Bingux patch: what time it is for the animations of this window: the system's, or the manual clock's. Every animation reads
    /// its frames' times here, so a test that drives the manual clock sees the same motion whatever load the machine is under.
    pub fn now(&self) -> Instant {
        match self.0.manual.load(Ordering::Relaxed) {
            REAL => Instant::now(),
            nanoseconds => epoch() + Duration::from_nanos(nanoseconds),
        }
    }

    /// Bingux patch: stops reading the system's time. From now on [`now`](Self::now) is where [`advance`](Self::advance) puts it;
    /// it starts at the system's time of this call, so an animation already running sees no jump.
    pub fn use_manual_time(&self) {
        let now = Instant::now().saturating_duration_since(epoch());
        let nanoseconds = u64::try_from(now.as_nanos()).unwrap_or(u64::MAX - 1);
        self.0
            .manual
            .store(nanoseconds.min(REAL - 1), Ordering::Relaxed);
    }

    /// Bingux patch: whether the clock stands still until [`advance`](Self::advance) moves it.
    pub fn is_manual(&self) -> bool {
        self.0.manual.load(Ordering::Relaxed) != REAL
    }

    /// Bingux patch: moves the manual clock on by `by`. Nothing happens on a clock that reads the system's time.
    pub fn advance(&self, by: Duration) {
        let nanoseconds = u64::try_from(by.as_nanos()).unwrap_or(u64::MAX - 1);
        let _ = self
            .0
            .manual
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |now| {
                (now != REAL).then(|| now.saturating_add(nanoseconds).min(REAL - 1))
            });
    }
}

/// Where the manual clock's zero is: the first time anything asked.
fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}
