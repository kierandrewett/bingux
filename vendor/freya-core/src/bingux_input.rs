//! Bingux patch: input state and tuning shared by every host.
//!
//! The window driver (`freya-winit`) and the embedded host (`bingux_ui::embed`) feed Freya
//! events from different places, but a component asks the same questions of both: which
//! modifier keys are held right now, and how far does one wheel notch move the content.

use std::sync::OnceLock;
#[cfg(not(feature = "test-harness"))]
use std::sync::atomic::{AtomicU32, Ordering};

use keyboard_types::Modifiers;

#[cfg(not(feature = "test-harness"))]
static LIVE: AtomicU32 = AtomicU32::new(0);

// A build with the test harness (`bingux-ui`'s `testing` feature) keeps the held modifiers per thread: tests run side by
// side in one process, each on a thread of its own with a keyboard of its own, and one test's Alt held must not be seen
// by another. A host has one input thread, which is also the thread its components run on.
#[cfg(feature = "test-harness")]
thread_local! {
    static LIVE: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Records the keyboard modifiers held now. Pointer events carry no modifiers, so the host
/// stores each change here and a press handler reads it at press time, which is exact, unlike
/// tracking Alt from key events (it goes stale when focus leaves the window).
pub fn set_live_modifiers(modifiers: Modifiers) {
    #[cfg(not(feature = "test-harness"))]
    LIVE.store(modifiers.bits(), Ordering::Relaxed);
    #[cfg(feature = "test-harness")]
    LIVE.with(|live| live.set(modifiers.bits()));
}

/// Modifiers held on the keyboard at this moment, across all windows.
pub fn live_modifiers() -> Modifiers {
    #[cfg(not(feature = "test-harness"))]
    let bits = LIVE.load(Ordering::Relaxed);
    #[cfg(feature = "test-harness")]
    let bits = LIVE.with(std::cell::Cell::get);
    Modifiers::from_bits_truncate(bits)
}

fn read(name: &str, default: f64, min: f64, max: f64) -> f64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|value| value.is_finite())
        .map_or(default, |value| value.clamp(min, max))
}

/// Pixels per wheel notch (`BINGUX_WHEEL_STEP`, default 64; upstream 53).
pub fn wheel_step() -> f64 {
    static VALUE: OnceLock<f64> = OnceLock::new();
    *VALUE.get_or_init(|| read("BINGUX_WHEEL_STEP", 64.0, 8.0, 400.0))
}

/// Touchpad movement factor (`BINGUX_TOUCHPAD_FACTOR`, default 1; upstream 2).
pub fn touchpad_factor() -> f64 {
    static VALUE: OnceLock<f64> = OnceLock::new();
    *VALUE.get_or_init(|| read("BINGUX_TOUCHPAD_FACTOR", 1.0, 0.1, 8.0))
}
