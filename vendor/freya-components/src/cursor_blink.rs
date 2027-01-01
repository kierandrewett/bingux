use std::time::Duration;

use freya_animation::prelude::*;
use freya_core::prelude::*;

// Duration of the animation
const ANIMATION_TIME: Duration = Duration::from_millis(100);
// Delay between animations
const WAIT_ANIMATION_TIME: Duration = Duration::from_millis(750);
// Time until the animation is started since the last reset (key down, mouse click)
const ANIMATION_TIMEOUT: Duration = Duration::from_millis(500);

/// Bingux patch: freya-sdk's `Timeout` with its instants read from [`freya_core::clock`], so a test clock that moves the
/// timer moves the time since the last reset too (the SDK's own mixes a test clock's timer with the real `Instant`, and
/// never reports the time as elapsed).
#[derive(Clone, Copy, PartialEq)]
pub struct Timeout {
    elapsed: State<bool>,
    instant: State<std::time::Instant>,
}

impl Timeout {
    /// You most likely want to use [`use_timeout`].
    pub fn create(duration: Duration) -> Self {
        let mut elapsed = State::create(false);
        let instant = State::create(freya_core::clock::now());

        spawn(async move {
            loop {
                timer(duration).await;
                if freya_core::clock::elapsed(*instant.read()) >= duration && !elapsed() {
                    elapsed.set(true);
                }
            }
        });

        Timeout { elapsed, instant }
    }

    /// Check if the timeout has passed its specified [Duration].
    pub fn elapsed(&self) -> bool {
        (self.elapsed)()
    }

    /// Reset the timer.
    pub fn reset(&mut self) {
        self.instant.set_if_modified(freya_core::clock::now());
        self.elapsed.set_if_modified(false);
    }
}

/// Create a timeout with a given [Duration].
pub fn use_timeout(duration: impl FnOnce() -> Duration) -> Timeout {
    use_hook(|| Timeout::create(duration()))
}

/// A hook that manages the cursor blink animation with a typing timeout.
/// When the user types, the cursor stays visible. After the timeout elapses,
/// the cursor starts blinking again.
pub fn use_cursor_blink(enable: bool, color: Color) -> (Timeout, Color) {
    let movement_timeout = use_timeout(|| ANIMATION_TIMEOUT);

    let cursor_blink = use_animation_with_dependencies(
        &(enable, movement_timeout.elapsed()),
        |conf, (enable, movement_elapsed)| {
            // Only animate it when focused and there has been no recent movement
            // If that's not the case, then it will be reset to the initial value,
            // 255, and thus show statically
            if *enable && *movement_elapsed {
                conf.on_creation(OnCreation::Run);
                conf.on_change(OnChange::Rerun);
                conf.on_finish(OnFinish::reverse_with_delay(WAIT_ANIMATION_TIME));
            }
            AnimNum::new(255., 0.).duration(ANIMATION_TIME)
        },
    );

    let cursor_color = color.with_a(cursor_blink.get().value() as u8);

    (movement_timeout, cursor_color)
}
