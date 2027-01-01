use std::{
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

use tracing::info;

use crate::prelude::consume_root_context;

struct Inner {
    speed: AtomicU32,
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

    /// Bingux patch: what time it is for the animations of this window: [`crate::clock::now`], the one clock of the app, which
    /// is the system's in a window and the test clock under a test. Every animation reads its frames' times here, so a test that
    /// moves the test clock sees the same motion whatever load the machine is under.
    pub fn now(&self) -> Instant {
        crate::clock::now()
    }

    /// Bingux patch: puts the calling thread on the test clock for good, for a root that is driven outside a `Snapshot` (which
    /// installs the test clock itself). The clock starts at the system's time of the first install, so an animation already
    /// running sees no jump.
    #[cfg(feature = "test-harness")]
    pub fn use_manual_time(&self) {
        std::mem::forget(crate::clock::test::install());
    }

    /// Bingux patch: whether the calling thread reads the test clock, which stands still until [`advance`](Self::advance) moves it.
    #[cfg(feature = "test-harness")]
    pub fn is_manual(&self) -> bool {
        crate::clock::test::active()
    }

    /// Bingux patch: moves the test clock on by `by`, and wakes the timers that come due. Nothing moves on a thread that reads
    /// the system's time.
    #[cfg(feature = "test-harness")]
    pub fn advance(&self, by: Duration) {
        if crate::clock::test::active() {
            crate::clock::test::advance(by);
        }
    }
}
