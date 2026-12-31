//! Bingux patch: input state and tuning shared by every host.
//!
//! The window driver (`freya-winit`) and the embedded host (`bingux_ui::embed`) feed Freya
//! events from different places, but a component asks the same questions of both: which
//! modifier keys are held right now, and how far does one wheel notch move the content.

use std::sync::OnceLock;
#[cfg(not(feature = "test-harness"))]
use std::sync::atomic::{AtomicU32, Ordering};

use keyboard_types::Modifiers;

use crate::events::data::WheelSource;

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

/// How a view turns wheel input into the thing it moves: its **units** (pixels, rows, steps).
///
/// One declaration per view, the same for every caller: a scroll view (`ScrollView::wheel_steps`), a slider
/// (`SeekSlider::wheel`), a pill (`Pill::on_wheel`) and a plugin that hears the compositor's notches
/// ([`WheelStep::units_for_notches`]). It answers the two questions the QML shell asks of each surface: how far does one
/// line notch move the view, and how many pixels of a touchpad's delta make one unit. [`WheelStep::pixels`] is the plain
/// scroll distance; [`WheelStep::rows`] and [`WheelStep::steps`] count whole units and carry the remainder in a
/// [`WheelRemainder`]. [`WheelStep::default`] is the global [`wheel_step`] px a notch (64), the distance of every view
/// whose QML sets none.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WheelStep {
    notch: f64,
    pixel_divisor: f64,
    size: f64,
    whole: bool,
}

impl Default for WheelStep {
    fn default() -> Self {
        Self::pixels(wheel_step())
    }
}

impl WheelStep {
    /// A view that moves `per_notch` px for a line notch and as far as the touchpad's delta (the QML's `pixelDelta` as
    /// is), with no rounding.
    pub const fn pixels(per_notch: f64) -> Self {
        Self {
            notch: per_notch,
            pixel_divisor: 1.0,
            size: 1.0,
            whole: false,
        }
    }

    /// A view that moves `per_notch` rows of `row` px for a line notch, and one row for each `row` px of a touchpad's
    /// delta, in whole rows: the rest of a turn is kept for the next ([`WheelRemainder`]).
    pub const fn rows(per_notch: f64, row: f64) -> Self {
        Self {
            notch: per_notch,
            pixel_divisor: row,
            size: row,
            whole: true,
        }
    }

    /// A control with `per_notch` steps for a line notch and one step for each `pixels_per_step` px of a touchpad's
    /// delta, in whole steps with the remainder kept. What a step is (a volume's 5 %, a media position's 5 s) is the
    /// control's.
    pub const fn steps(per_notch: f64, pixels_per_step: f64) -> Self {
        Self {
            notch: per_notch,
            pixel_divisor: pixels_per_step,
            size: 1.0,
            whole: true,
        }
    }

    /// The same rule with fractional units (a zoom that follows a touchpad smoothly).
    pub const fn smooth(mut self) -> Self {
        self.whole = false;
        self
    }

    /// Units a line notch moves.
    pub fn per_notch(&self) -> f64 {
        self.notch
    }

    /// Pixels the content moves for one unit (`1` unless the units are rows).
    pub fn unit_size(&self) -> f64 {
        self.size
    }

    /// Pixels the content moves for a line notch.
    pub fn line_pixels(&self) -> f64 {
        self.notch * self.size
    }

    /// Whether the units are whole numbers (the remainder is kept between events).
    pub fn is_whole(&self) -> bool {
        self.whole
    }

    /// The units of a wheel event delivered to a view: `delta` is the event's, in the pixels a host gives it. A line
    /// notch arrives as [`wheel_step`] px (the host scaled it), so it is `delta / wheel_step()` notches; a touchpad's
    /// delta is pixels; a scroll made by code (`Custom`, a screen reader's) is pixels of content.
    pub fn units(&self, source: WheelSource, delta: f64) -> f64 {
        match source {
            WheelSource::Line => delta * (self.notch / wheel_step()),
            WheelSource::Pixel => delta / self.pixel_divisor,
            WheelSource::Custom => delta / self.size,
        }
    }

    /// The units of `notches` line notches, for a host that hears the compositor's scroll axis (a plugin).
    pub fn units_for_notches(&self, notches: f64) -> f64 {
        notches * self.notch
    }
}

/// The wheel rule of a scroll view: one [`WheelStep`] for each axis, and the QML's own rule for a Shift-swapped wheel
/// (`DataTable.qml`'s Shift and wheel moves 34 px columns, while a mouse's separate horizontal wheel moves 136 px as is).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WheelSteps {
    /// The vertical axis.
    pub vertical: WheelStep,
    /// The horizontal axis, for a wheel that turns sideways.
    pub horizontal: WheelStep,
    /// The horizontal axis for the vertical wheel swapped sideways by Shift (or by inverting the wheel), when it differs
    /// from `horizontal`.
    pub swapped: Option<WheelStep>,
}

impl WheelSteps {
    /// The rules of the x and y movements of an event, whether the wheel was swapped sideways.
    pub fn axes(&self, swapped: bool) -> (WheelStep, WheelStep) {
        let x = if swapped {
            self.swapped.unwrap_or(self.horizontal)
        } else {
            self.horizontal
        };
        (x, self.vertical)
    }
}

/// The two axes' [`WheelRemainder`]s of a scroll view.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WheelRemainders {
    /// Horizontal.
    pub x: WheelRemainder,
    /// Vertical.
    pub y: WheelRemainder,
}

impl WheelRemainders {
    /// How far a wheel event moves the content, in pixels, `(x, y)`: `dx` and `dy` are the event's own deltas, already
    /// swapped when `swapped`.
    pub fn pixels(
        &mut self,
        steps: &WheelSteps,
        source: WheelSource,
        swapped: bool,
        dx: f64,
        dy: f64,
    ) -> (f64, f64) {
        let (x, y) = steps.axes(swapped);
        (
            self.x.take(&x, x.units(source, dx)) * x.unit_size(),
            self.y.take(&y, y.units(source, dy)) * y.unit_size(),
        )
    }
}

/// What a whole-unit [`WheelStep`] keeps between events: the part of a turn that was not a whole unit yet. A view or
/// control owns one per axis.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WheelRemainder {
    kept: f64,
}

impl WheelRemainder {
    /// Adds `units` and returns what the view moves by now: `units` themselves for a smooth step, else the whole units
    /// the sum holds, the rest staying kept.
    pub fn take(&mut self, step: &WheelStep, units: f64) -> f64 {
        if !step.whole {
            return units;
        }
        self.kept += units;
        let whole = self.kept.trunc();
        self.kept -= whole;
        whole
    }

    /// Forgets the kept part (the control was disabled, or what it adjusts changed).
    pub fn clear(&mut self) {
        self.kept = 0.0;
    }
}
