//! Bingux patch: input state and tuning shared by every host.
//!
//! The window driver (`freya-winit`) and the embedded host (`bingux_ui::embed`) feed Freya
//! events from different places, but a component asks the same questions of both: which
//! modifier keys are held right now, and how far does one wheel notch move the content.

use std::sync::{
    OnceLock,
    atomic::{AtomicU32, Ordering},
};

use keyboard_types::Modifiers;

static LIVE: AtomicU32 = AtomicU32::new(0);

/// Records the keyboard modifiers held now. Pointer events carry no modifiers, so the host
/// stores each change here and a press handler reads it at press time, which is exact, unlike
/// tracking Alt from key events (it goes stale when focus leaves the window).
pub fn set_live_modifiers(modifiers: Modifiers) {
    LIVE.store(modifiers.bits(), Ordering::Relaxed);
}

/// Modifiers held on the keyboard at this moment, across all windows.
pub fn live_modifiers() -> Modifiers {
    Modifiers::from_bits_truncate(LIVE.load(Ordering::Relaxed))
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

thread_local! {
    static FOCUS_WRAP: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Records that Tab (`forward`) or Shift+Tab moved the focus past the last or the first focusable node and wrapped round to the
/// other end. A host that gives the keyboard to something else at the ends reads it with [`take_focus_wrap`].
pub fn note_focus_wrap(forward: bool) {
    FOCUS_WRAP.with(|wrap| wrap.set(Some(forward)));
}

/// Takes the last wrap of the focus on this thread: `Some(true)` past the last node, `Some(false)` past the first.
pub fn take_focus_wrap() -> Option<bool> {
    FOCUS_WRAP.with(std::cell::Cell::take)
}
