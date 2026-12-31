//! One pointer drag, for anything the pointer carries: a list item, a tab, a
//! handle on a canvas.
//!
//! A drag starts on a press ([`PointerDrag::begin`], or [`begin_at`] for a
//! long press that no event started), and from then on the pointer is
//! captured by the element that called [`PointerDrag::track`]: every move and
//! the release arrive there wherever the pointer is, and nothing under it
//! sees them, so it does not hover or press things on the way. The release
//! may be anywhere, including outside the window.
//!
//! Pointer events can arrive many times a frame, so the position goes into a
//! plain cell rather than a state: nothing re-renders on a move. A component
//! that animates what it drags runs [`Frames`] and reads
//! [`PointerDrag::pointer`] once a frame, and writes whatever state it draws
//! from once, so a drag costs at most one render a frame and never blocks the
//! event loop.
//!
//! [`begin_at`]: PointerDrag::begin_at

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use freya::prelude::*;

/// A point in window coordinates, in logical pixels.
pub type Point = (f32, f32);

/// The longest step a drag's physics is given at once, a frame at 60 Hz: a frame that took longer (a loaded machine, a stalled
/// window, a debugger) is run as several steps of this length, so the settle keeps up with the clock and a spring stays stable.
pub const FRAME: Duration = Duration::from_millis(16);

/// A drag in progress, or not. Clone it into each handler.
#[derive(Clone)]
pub struct PointerDrag {
    active: State<bool>,
    start: Rc<Cell<Point>>,
    latest: Rc<Cell<Point>>,
    touch: Rc<Cell<bool>>,
}

/// The drag state of the calling component. Call it during render.
pub fn use_pointer_drag() -> PointerDrag {
    let active = use_state(|| false);
    let (start, latest, touch) = use_hook(|| {
        (
            Rc::new(Cell::new((0.0, 0.0))),
            Rc::new(Cell::new((0.0, 0.0))),
            Rc::new(Cell::new(false)),
        )
    });
    PointerDrag {
        active,
        start,
        latest,
        touch,
    }
}

/// Whether the pointer is a finger.
pub fn is_touch(event: &Event<PointerEventData>) -> bool {
    matches!(event.data(), PointerEventData::Touch(_))
}

/// The window point of a pointer event.
pub fn point_of(event: &Event<PointerEventData>) -> Point {
    let at = event.global_location();
    (at.x as f32, at.y as f32)
}

impl PointerDrag {
    /// Whether a drag is on. Reactive: the caller renders again when it
    /// starts and ends, not on every move.
    pub fn is_active(&self) -> bool {
        *self.active.read()
    }

    /// Whether a drag is on, for a handler.
    pub fn is_active_now(&self) -> bool {
        *self.active.peek()
    }

    /// Whether the drag began with a finger.
    pub fn is_touch(&self) -> bool {
        self.touch.get()
    }

    /// Start a drag at the press `event`. Only the primary button or a finger
    /// starts one. The press goes no further, so what is under the handle does
    /// not also act on it. Returns whether a drag began.
    pub fn begin(&self, event: &Event<PointerEventData>) -> bool {
        if !event.data().is_primary() {
            return false;
        }
        event.stop_propagation();
        self.begin_at(point_of(event), is_touch(event));
        true
    }

    /// Start a drag with the pointer at `at`, for a drag no press event
    /// started: a long press on the item that fired its timer.
    pub fn begin_at(&self, at: Point, touch: bool) {
        self.start.set(at);
        self.latest.set(at);
        self.touch.set(touch);
        let mut active = self.active;
        active.set(true);
    }

    /// End the drag. The release or Escape handlers call this.
    pub fn end(&self) {
        let mut active = self.active;
        active.set_if_modified(false);
    }

    /// Where the pointer was when the drag began.
    pub fn start(&self) -> Point {
        self.start.get()
    }

    /// Where the pointer is now.
    pub fn pointer(&self) -> Point {
        self.latest.get()
    }

    /// How far the pointer has moved since the drag began.
    pub fn travelled(&self) -> Point {
        let (x, y) = self.latest.get();
        let (sx, sy) = self.start.get();
        (x - sx, y - sy)
    }

    /// Capture the pointer for the drag on `element`: while a drag is on,
    /// every move and the release arrive here first and are taken (nothing
    /// under the pointer hovers, and nothing is pressed by the release), the
    /// pointer's place is recorded, and Escape calls `on_cancel`. `on_release`
    /// gets the point where the pointer went up. Neither handler ends the drag
    /// unless it calls [`PointerDrag::end`].
    pub fn track<E: EventHandlersExt>(
        &self,
        element: E,
        on_release: impl Fn(Point) + 'static,
        on_cancel: impl Fn() + 'static,
    ) -> E {
        let moving = self.clone();
        let releasing = self.clone();
        let keying = self.clone();
        element
            .on_capture_global_pointer_move(move |event: Event<PointerEventData>| {
                if !moving.is_active_now() {
                    return;
                }
                event.prevent_default();
                moving.latest.set(point_of(&event));
            })
            // The capture phase, and the release is taken: what the pointer
            // was pressed on is not pressed by it. A finger that picked an
            // item up with a long press began on a row, and Freya would
            // otherwise report that row as pressed when the finger lifts.
            .on_capture_global_pointer_up(move |event: Event<PointerEventData>| {
                if !releasing.is_active_now() {
                    return;
                }
                event.prevent_default();
                let at = point_of(&event);
                releasing.latest.set(at);
                on_release(at);
            })
            .on_global_key_down(move |event: Event<KeyboardEventData>| {
                if keying.is_active_now() && event.key == Key::Named(NamedKey::Escape) {
                    event.stop_propagation();
                    on_cancel();
                }
            })
    }
}

/// The animation clock's time now, to be kept as the zero of a gesture's clock (`use_hook(clock_now)`).
pub(crate) fn clock_now() -> Instant {
    AnimationClock::get().now()
}

/// How long the animation clock has run since `epoch`: the time a gesture's pointer events happened at, from which its speed is
/// taken. It is the system's time in a window and the manual time in a test, so a gesture that a test drives frame by frame has
/// the speed the frames say. Call it from an event handler or during render.
pub(crate) fn clock_since(epoch: Instant) -> Duration {
    clock_now().saturating_duration_since(epoch)
}

/// A frame clock for what a drag animates. Clone it into each handler.
#[derive(Clone)]
pub struct Frames {
    running: Rc<Cell<bool>>,
    /// The app's animation clock: its speed scales every frame, as it does
    /// every `use_animation`, so a slowed clock slows a drag's settle too.
    clock: AnimationClock,
}

/// The frame clock of the calling component. Call it during render.
pub fn use_frames() -> Frames {
    let running = use_hook(|| Rc::new(Cell::new(false)));
    let clock = use_hook(AnimationClock::get);
    Frames { running, clock }
}

impl Frames {
    /// Call `tick` with the seconds of motion each frame stands for, once a frame, until it returns false: the time the frame took
    /// on the animation clock, at the speed of the clock. A frame that took longer than [`FRAME`] calls `tick` several times in a
    /// row, each with at most [`FRAME`], so the motion keeps up with the clock instead of slowing with the frames, and a spring
    /// is never stepped by more than it is stable for. Does nothing when the clock is already running: the running `tick` stays,
    /// so call it with the same work each time. The loop stops with the component.
    pub fn run(&self, mut tick: impl FnMut(f32) -> bool + 'static) {
        if self.running.replace(true) {
            return;
        }
        let running = self.running.clone();
        let clock = self.clock.clone();
        let ticker = RenderingTicker::get();
        let window = Platform::get().current_window();
        spawn(async move {
            let mut last = clock.now();
            loop {
                // A frame must come even if the last one changed nothing.
                window.request_redraw();
                ticker.tick().await;
                let now = clock.now();
                let took = now.saturating_duration_since(last);
                last = now;
                let mut left = clock.correct_elapsed_duration(took).as_secs_f32();
                let step = clock.correct_elapsed_duration(FRAME).as_secs_f32();
                let going = loop {
                    let seconds = left.min(step);
                    left -= seconds;
                    let going = tick(seconds);
                    if !going || left <= 0.0 {
                        break going;
                    }
                };
                if !going {
                    break;
                }
            }
            running.set(false);
        });
    }

    /// Whether the clock is running.
    pub fn is_running(&self) -> bool {
        self.running.get()
    }
}
