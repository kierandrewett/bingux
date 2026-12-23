//! The edge gesture: hover, the pill, drag, release (`TerminalSidebar.qml:202-411,1116-1262`).
//!
//! A state machine with no clock of its own and no idea what a surface is: the plugin tells it what the pointer did, with the
//! time, and what the world looks like ([`World`]); it answers with what to do ([`Finish`]) and what the pill looks like
//! ([`Pill`]). The rules are the QML's, with its own names, so the two read side by side.
//!
//! The press is a [`Phase`]: no press, a press that has not moved far enough to be a drag, a drag. Positions are in the pixels
//! of the sidebar's output; `cross` is the pointer's place along the edge (`y` for a side edge, `x` for the top one).

use std::time::{Duration, Instant};

use bingux_shell_host::Curve;

use crate::anim::{Pulse, Tween};
use crate::geometry::{
    BAR_HEIGHT, CLOSE_THRESHOLD, Edge, FOLLOW_THRESHOLD, Fractions, MOVE_SLOP, PILL_THICKNESS,
    Screen,
};

/// How long the pointer rests on the sensor before the pill shows (`revealDelay`).
pub const REVEAL_DELAY: Duration = Duration::from_millis(300);
/// How long the pill stays after the pointer left it (`dismiss`).
pub const DISMISS_DELAY: Duration = Duration::from_millis(2000);
/// The pill's fade in and out (`handleWindow.reveal`) and the boundary dimming (`boundaryOpacity`).
const FADE: Duration = Duration::from_millis(160);
/// How fast the pill follows the pointer along the edge (`animatedPosition`).
const FOLLOW: Duration = Duration::from_millis(80);

/// What the gesture reads of the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct World {
    pub edge: Edge,
    pub screen: Screen,
    /// The dock is on: the top-edge pill keeps clear of it.
    pub dock: bool,
    /// The sidebar is open (`opened`).
    pub opened: bool,
    /// The panel's size along its axis now (`panel.extent`, which follows a drag).
    pub extent: f64,
    /// How far the panel is out, 0 to 1 (`panel.reveal`).
    pub reveal: f64,
    /// The panel's window exists (`panel.visible`).
    pub panel_visible: bool,
    pub fullscreen: bool,
    pub detached: bool,
    /// A full-screen selector has the input (`inputSuspended`).
    pub suspended: bool,
    /// `desktop.sidebar`.
    pub enabled: bool,
    pub saved: Fractions,
}

impl World {
    /// Where the pill and the sensor sit along the inset axis when the panel is out (`handleOffset`).
    pub fn handle_offset(&self) -> f64 {
        (if self.edge == Edge::Top {
            BAR_HEIGHT
        } else {
            0.0
        }) + if self.panel_visible {
            self.extent * self.reveal
        } else {
            0.0
        }
    }

    /// Whether the edge sensor exists (`sensor.visible`): not detached, not suspended, and the sidebar is on, unless the panel
    /// is covering the sensor's place and is not open or being dragged.
    pub fn sensor_visible(&self, pressed: bool) -> bool {
        !self.detached
            && !self.suspended
            && self.enabled
            && (!self.panel_visible || self.opened || pressed)
    }
}

/// Which input surface the pointer is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    /// The strip along the edge. It follows the pointer along the edge (`tracksEdge`) and is stationary during a drag.
    Sensor,
    /// The pill.
    Pill,
}

/// What a press holds of the world as it was when it began (`beginGesture`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Press {
    /// Where it began.
    pub area: Area,
    origin: (f64, f64),
    cross: f64,
    /// How far out the panel was (`initialExtent`).
    initial_extent: f64,
    /// Whether the sidebar was open (`startedOpen`).
    pub started_open: bool,
    /// `handleOffset` then: the pill's input holds still there (`gestureOffset`).
    pub handle_offset: f64,
    /// The sensor's input offset then (`sensorGrabOffset`).
    pub sensor_offset: f64,
    /// Where along the edge the pill was (`handleGrabPosition`).
    pub pill_position: f64,
}

/// Where the press is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    /// No button is held.
    Idle,
    /// A button went down and has not moved 6 px.
    Pressed(Press),
    /// It moved: the panel follows.
    Dragging(Press),
}

impl Phase {
    /// The press, while there is one.
    pub fn press(&self) -> Option<&Press> {
        match self {
            Self::Idle => None,
            Self::Pressed(press) | Self::Dragging(press) => Some(press),
        }
    }
}

/// What a release decided.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Finish {
    /// Nothing: the press never became a drag, or no gesture was on.
    Nothing,
    /// Open the sidebar, with the size the drag chose when it chose one.
    Open {
        width_fraction: Option<f64>,
        height_fraction: Option<f64>,
    },
    /// Close it: the drag ended under the threshold.
    Close,
}

/// How the pill looks now (`GripArtwork`, `:1166-1186`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pill {
    /// The window's fade: its own reveal times the boundary dimming.
    pub opacity: f64,
    /// How far the pill is still sliding in from the edge, 1 hidden to 0 in place.
    pub hidden: f64,
    pub thickness: f64,
    pub length: f64,
    /// The pill is accent coloured (pressed, or pulsing).
    pub accent: bool,
    pub scale: f64,
    /// The pill's own opacity.
    pub ink_opacity: f64,
}

/// The gesture.
#[derive(Clone, Debug)]
pub struct Gesture {
    pub handle_visible: bool,
    pub pointer_position: f64,
    pub following_pointer: bool,
    follow_position: f64,
    animated: Tween,
    /// `handleWindow.reveal`.
    handle_reveal: Tween,
    /// `boundaryOpacity`.
    boundary: Tween,
    pulse: Pulse,
    phase: Phase,
    /// The extent a drag chose, while the panel is sized by it (`useDragSize`, `dragExtent`). It outlives the drag when the
    /// drag closed the panel, so that the panel keeps its size while it slides away.
    drag_size: Option<f64>,
    pill_hovered: bool,
    sensor_hovered: bool,
    reveal_delay: Option<Instant>,
    dismiss: Option<Instant>,
    reduced: bool,
}

impl Gesture {
    /// A gesture at rest.
    pub fn new(now: Instant, reduced_motion: bool) -> Self {
        Self {
            handle_visible: false,
            pointer_position: 200.0,
            following_pointer: false,
            follow_position: 200.0,
            animated: Tween::at(200.0, now),
            handle_reveal: Tween::at(0.0, now),
            boundary: Tween::at(0.0, now),
            pulse: Pulse::new(reduced_motion),
            phase: Phase::Idle,
            drag_size: None,
            pill_hovered: false,
            sensor_hovered: false,
            reveal_delay: None,
            dismiss: None,
            reduced: reduced_motion,
        }
    }

    fn duration(&self, duration: Duration) -> Duration {
        if self.reduced {
            Duration::ZERO
        } else {
            duration
        }
    }

    /// Where the press is.
    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// `gestureActive`.
    pub fn gesture_active(&self) -> bool {
        self.phase != Phase::Idle
    }

    /// `dragging`.
    pub fn dragging(&self) -> bool {
        matches!(self.phase, Phase::Dragging(_))
    }

    /// `pillAllowed`: the pointer is in the middle of the edge and, on the top edge, the pill would not reach the dock.
    pub fn pill_allowed(&self, world: &World) -> bool {
        let (start, end) = world.screen.handle_range(world.edge);
        self.pointer_position >= start
            && self.pointer_position < end
            && (world.edge != Edge::Top
                || world.handle_offset() + PILL_THICKNESS <= world.screen.usable_bottom(world.dock))
    }

    /// `handleHovered`.
    pub fn handle_hovered(&self, world: &World) -> bool {
        self.pill_allowed(world)
            && (self.pill_hovered
                || (world.sensor_visible(self.gesture_active()) && self.sensor_hovered)
                || self.gesture_active())
    }

    /// `handleWindow.revealed`.
    pub fn revealed(&self, world: &World) -> bool {
        !world.fullscreen
            && (self.gesture_active()
                || (self.pill_allowed(world)
                    && world.sensor_visible(self.gesture_active())
                    && self.handle_visible))
    }

    /// `pillPainted`: the pill has some opacity on screen.
    pub fn pill_painted(&self, now: Instant) -> bool {
        self.handle_reveal.value(now) > 0.0 && self.boundary.value(now) > 0.0
    }

    /// `animatedPosition`: where the pill is along the edge.
    pub fn animated_position(&self, now: Instant) -> f64 {
        self.animated.value(now)
    }

    /// `handleWindow.visible`: the pill's window exists.
    pub fn pill_window_visible(&self, world: &World, now: Instant) -> bool {
        !world.detached
            && !world.suspended
            && (self.revealed(world) || self.handle_reveal.value(now) > 0.0)
    }

    /// `gripWindow.visible`: the drag copy of the pill.
    pub fn grip_visible(&self, world: &World, now: Instant) -> bool {
        !world.fullscreen
            && self.gesture_active()
            && (self.pill_allowed(world) || self.boundary.value(now) > 0.0)
    }

    fn set_follow(&mut self, value: f64, now: Instant) {
        if (self.follow_position - value).abs() < f64::EPSILON {
            return;
        }
        self.follow_position = value;
        // `Behavior on animatedPosition` runs only while the pill is painted.
        if self.pill_painted(now) {
            let duration = self.duration(FOLLOW);
            self.animated.go(value, duration, Curve::OutCubic, now);
        } else {
            self.animated.set(value, now);
        }
    }

    /// `trackPointer`.
    pub fn track_pointer(&mut self, position: f64, now: Instant) {
        let was_painted = self.pill_painted(now);
        self.pointer_position = position;
        if !was_painted {
            self.set_follow(position, now);
            self.following_pointer = false;
            return;
        }
        if self.gesture_active() || (position - self.follow_position).abs() >= FOLLOW_THRESHOLD {
            self.following_pointer = true;
        }
        if self.following_pointer {
            self.set_follow(position, now);
        }
    }

    /// `hintDrag`: the pill pulses, to say it is dragged and not clicked.
    pub fn hint_drag(&mut self, now: Instant) {
        self.handle_visible = true;
        self.dismiss = None;
        self.pulse.restart(now);
    }

    /// `hintStrength`.
    pub fn hint_strength(&self, now: Instant) -> f64 {
        self.pulse.value(now)
    }

    /// Whether the hint pulse runs.
    pub fn hinting(&self, now: Instant) -> bool {
        self.pulse.running(now)
    }

    /// The pointer came onto an input surface (`EdgeGesture.onEntered`).
    pub fn entered(&mut self, area: Area, cross: f64, now: Instant) {
        match area {
            Area::Sensor => self.sensor_hovered = true,
            Area::Pill => self.pill_hovered = true,
        }
        self.dismiss = None;
        if area == Area::Sensor {
            self.track_pointer(cross, now);
        }
        if !self.handle_visible {
            self.reveal_delay = Some(now + REVEAL_DELAY);
        }
    }

    /// The pointer left it (`onExited`).
    pub fn exited(&mut self, area: Area, now: Instant) {
        match area {
            Area::Sensor => self.sensor_hovered = false,
            Area::Pill => self.pill_hovered = false,
        }
        self.reveal_delay = None;
        if !self.gesture_active() {
            self.dismiss = Some(now + DISMISS_DELAY);
        }
    }

    /// A press on `area` at the output's pixels `origin`; `cross` is where along the edge. Returns whether the press is taken:
    /// outside the middle of the edge it is not, and goes to what is under the surface (`mouse.accepted = false`).
    /// `sensor_offset` is where the sensor sits now along the inset axis.
    pub fn pressed(
        &mut self,
        area: Area,
        origin: (f64, f64),
        cross: f64,
        world: &World,
        sensor_offset: f64,
        now: Instant,
    ) -> bool {
        self.reveal_delay = None;
        if !self.pill_allowed(world) {
            return false;
        }
        // `beginGesture`.
        self.dismiss = None;
        let press = Press {
            area,
            origin,
            cross,
            initial_extent: if world.opened {
                world.extent * world.reveal
            } else {
                0.0
            },
            started_open: world.opened,
            handle_offset: world.handle_offset(),
            sensor_offset,
            pill_position: self.animated_position(now),
        };
        self.phase = Phase::Pressed(press);
        self.track_pointer(cross, now);
        self.handle_visible = true;
        true
    }

    /// The pointer moved while a button is held at `at` (`updateGesture`). Returns whether the drag size changed, which the
    /// caller follows by setting the panel's reveal to `drag extent / extent`.
    pub fn moved(&mut self, at: (f64, f64), world: &World, now: Instant) -> bool {
        let Some(press) = self.phase.press().copied() else {
            return false;
        };
        let along = if world.edge == Edge::Top {
            at.0 - press.origin.0
        } else {
            at.1 - press.origin.1
        };
        self.track_pointer(press.cross + along, now);
        let (dx, dy) = (at.0 - press.origin.0, at.1 - press.origin.1);
        if !self.dragging() && dx.hypot(dy) < MOVE_SLOP {
            return false;
        }
        let distance = match world.edge {
            Edge::Top => dy,
            Edge::Left => dx,
            Edge::Right => -dx,
        };
        let maximum = world.screen.maximum_extent(world.edge);
        self.drag_size = Some((press.initial_extent + distance).clamp(0.0, maximum.max(0.0)));
        self.phase = Phase::Dragging(press);
        true
    }

    /// The pointer moved with no button held, on the sensor (`onPositionChanged`, the `tracksEdge` branch).
    pub fn hovered(&mut self, area: Area, cross: f64, now: Instant) {
        if area == Area::Sensor && !self.gesture_active() {
            self.track_pointer(cross, now);
        }
    }

    /// The button went up (`onReleased`, then `finishGesture(false)`); `at` is where.
    pub fn released(&mut self, at: (f64, f64), world: &World, now: Instant) -> Finish {
        self.moved(at, world, now);
        let finish = self.finish(false, world, now);
        self.dismiss = Some(now + DISMISS_DELAY);
        finish
    }

    /// The press was taken away (`onCanceled`).
    pub fn cancelled(&mut self, world: &World, now: Instant) -> Finish {
        self.finish(true, world, now)
    }

    /// `finishGesture`.
    fn finish(&mut self, cancelled: bool, world: &World, now: Instant) -> Finish {
        let phase = std::mem::replace(&mut self.phase, Phase::Idle);
        let press = match phase {
            Phase::Idle => return Finish::Nothing,
            Phase::Pressed(_) => {
                if !cancelled {
                    self.hint_drag(now);
                }
                return Finish::Nothing;
            }
            Phase::Dragging(press) => press,
        };
        let extent = self.drag_size.unwrap_or(0.0);
        if cancelled && press.started_open {
            self.drag_size = None;
            return Finish::Open {
                width_fraction: None,
                height_fraction: None,
            };
        }
        if !cancelled && extent.round() >= CLOSE_THRESHOLD {
            let screen = world.screen;
            self.drag_size = None;
            return if world.edge == Edge::Top {
                Finish::Open {
                    width_fraction: None,
                    height_fraction: Some(extent / screen.height),
                }
            } else {
                Finish::Open {
                    width_fraction: Some(screen.min_side_width().max(extent) / screen.width),
                    height_fraction: None,
                }
            };
        }
        // The size stays until the panel is gone: it slides out at the size it was dragged to.
        self.handle_visible = false;
        Finish::Close
    }

    /// A fullscreen window came up: the gesture and the pill end (`onFullscreenWindowChanged`).
    pub fn fullscreen_began(&mut self) {
        self.phase = Phase::Idle;
        self.drag_size = None;
        self.handle_visible = false;
    }

    /// The panel went away (`panel.onVisibleChanged`): the next size is the saved one.
    pub fn panel_hidden(&mut self) {
        self.drag_size = None;
    }

    /// The size the panel was dragged to, while the panel is sized by it.
    pub fn drag(&self) -> Option<f64> {
        self.drag_size
    }

    /// Runs what is due at `now`: the reveal delay, the dismiss timer, the pulse ending, and the pill's fades following the
    /// state. Call it before reading anything, whenever a frame is due.
    pub fn advance(&mut self, world: &World, now: Instant) {
        if self.reveal_delay.is_some_and(|at| at <= now) {
            self.reveal_delay = None;
            if self.handle_hovered(world) && !world.suspended && !world.detached {
                self.handle_visible = true;
            }
        }
        if self.pulse.finished(now) {
            self.pulse.collect();
            self.dismiss = Some(now + DISMISS_DELAY);
        }
        if self.dismiss.is_some_and(|at| at <= now) {
            self.dismiss = None;
            if !self.gesture_active() && !self.handle_hovered(world) {
                self.handle_visible = false;
                self.following_pointer = false;
            }
        }
        let fade = self.duration(FADE);
        let target = if self.revealed(world) { 1.0 } else { 0.0 };
        self.handle_reveal.go(target, fade, Curve::OutCubic, now);
        let target = if self.pill_allowed(world) { 1.0 } else { 0.0 };
        self.boundary.go(target, fade, Curve::OutCubic, now);
    }

    /// When the gesture next needs a turn without anything arriving: now while something moves, else its next timer.
    pub fn next_due(&self, now: Instant) -> Option<Instant> {
        let mut due: Option<Instant> = None;
        let mut sooner = |at: Option<Instant>| {
            if let Some(at) = at {
                due = Some(due.map_or(at, |current| current.min(at)));
            }
        };
        sooner(self.reveal_delay);
        sooner(self.dismiss);
        sooner(self.animated.due(now));
        sooner(self.handle_reveal.due(now));
        sooner(self.boundary.due(now));
        sooner(self.pulse.running(now).then_some(now));
        sooner(self.pulse.finished(now).then_some(now));
        due
    }

    /// What the pill looks like at `now`.
    pub fn pill(&self, world: &World, now: Instant) -> Pill {
        let reveal = self.handle_reveal.value(now);
        let hovered = self.handle_hovered(world);
        let down = self.pill_pressed();
        let hint = self.hint_strength(now);
        Pill {
            opacity: reveal * self.boundary.value(now),
            hidden: 1.0 - reveal,
            thickness: if down {
                5.0
            } else if hovered {
                4.0
            } else {
                3.0
            },
            length: if down {
                38.0
            } else if hovered {
                48.0
            } else {
                44.0
            },
            accent: down || self.hinting(now),
            scale: if self.reduced { 1.0 } else { 1.0 + hint * 0.18 },
            ink_opacity: (if hovered { 0.85 } else { 0.5 })
                + hint * (if hovered { 0.15 } else { 0.5 }),
        }
    }

    /// Whether the pill is pressed (`handleButton.down`).
    pub fn pill_pressed(&self) -> bool {
        self.phase
            .press()
            .is_some_and(|press| press.area == Area::Pill)
    }

    /// Whether the pointer is on the sensor.
    pub fn sensor_hovered(&self) -> bool {
        self.sensor_hovered
    }

    /// Whether the pointer is on the pill.
    pub fn pill_hovered(&self) -> bool {
        self.pill_hovered
    }

    /// The pill's place along the edge for its input, which holds still while a press is held.
    pub fn capture_position(&self, now: Instant) -> f64 {
        match self.phase.press() {
            Some(press) => press.pill_position,
            None => self.animated_position(now),
        }
    }

    /// Whether the pill's reveal delay is pending.
    pub fn reveal_pending(&self) -> bool {
        self.reveal_delay.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Screen = Screen {
        width: 1920.0,
        height: 1080.0,
    };

    fn world() -> World {
        World {
            edge: Edge::Right,
            screen: SCREEN,
            dock: true,
            opened: false,
            extent: 576.0,
            reveal: 0.0,
            panel_visible: false,
            fullscreen: false,
            detached: false,
            suspended: false,
            enabled: true,
            saved: Fractions::default(),
        }
    }

    fn ms(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    #[test]
    fn the_pill_shows_after_the_pointer_rests_on_the_sensor() {
        let base = Instant::now();
        let w = world();
        let mut gesture = Gesture::new(base, false);
        gesture.entered(Area::Sensor, 540.0, base);
        gesture.advance(&w, ms(base, 299));
        assert!(!gesture.handle_visible);
        gesture.advance(&w, ms(base, 300));
        assert!(gesture.handle_visible);
        assert!(gesture.revealed(&w));
        gesture.advance(&w, ms(base, 301));
        assert!(gesture.pill_window_visible(&w, ms(base, 301)));
        assert!(gesture.pill(&w, ms(base, 301)).opacity < 1.0, "it fades in");
        assert_eq!(gesture.pill(&w, ms(base, 600)).opacity, 1.0);
    }

    #[test]
    fn the_pill_goes_two_seconds_after_the_pointer_left() {
        let base = Instant::now();
        let w = world();
        let mut gesture = Gesture::new(base, false);
        gesture.entered(Area::Sensor, 540.0, base);
        gesture.advance(&w, ms(base, 300));
        gesture.exited(Area::Sensor, ms(base, 400));
        gesture.advance(&w, ms(base, 2399));
        assert!(gesture.handle_visible);
        gesture.advance(&w, ms(base, 2400));
        assert!(!gesture.handle_visible);
    }

    #[test]
    fn the_edge_outside_the_middle_takes_no_press() {
        let base = Instant::now();
        let w = world();
        let mut gesture = Gesture::new(base, false);
        gesture.entered(Area::Sensor, 100.0, base);
        assert!(!gesture.pill_allowed(&w));
        assert!(!gesture.pressed(Area::Sensor, (1919.0, 100.0), 100.0, &w, 0.0, base));
        assert!(!gesture.gesture_active());
        gesture.entered(Area::Sensor, 540.0, base);
        assert!(gesture.pressed(Area::Sensor, (1919.0, 540.0), 540.0, &w, 0.0, base));
        assert!(gesture.gesture_active());
    }

    #[test]
    fn a_drag_inward_sets_the_extent_and_a_long_one_opens() {
        let base = Instant::now();
        let w = world();
        let mut gesture = Gesture::new(base, false);
        gesture.entered(Area::Sensor, 540.0, base);
        gesture.pressed(Area::Sensor, (1919.0, 540.0), 540.0, &w, 0.0, base);
        assert!(
            !gesture.moved((1917.0, 540.0), &w, base),
            "under 6 px changes nothing"
        );
        assert!(gesture.moved((1519.0, 540.0), &w, base));
        assert_eq!(gesture.drag(), Some(400.0));
        let finish = gesture.released((1519.0, 540.0), &w, ms(base, 50));
        assert_eq!(
            finish,
            Finish::Open {
                width_fraction: Some(400.0 / 1920.0),
                height_fraction: None
            }
        );
        assert_eq!(gesture.drag(), None);
        assert_eq!(gesture.phase(), Phase::Idle);
    }

    #[test]
    fn a_drag_under_150_pixels_closes_and_keeps_its_size_until_the_panel_is_gone() {
        let base = Instant::now();
        let w = world();
        let mut gesture = Gesture::new(base, false);
        gesture.entered(Area::Sensor, 540.0, base);
        gesture.pressed(Area::Sensor, (1919.0, 540.0), 540.0, &w, 0.0, base);
        gesture.moved((1800.0, 540.0), &w, base);
        assert_eq!(gesture.released((1800.0, 540.0), &w, base), Finish::Close);
        assert!(!gesture.handle_visible);
        assert_eq!(gesture.drag(), Some(119.0));
        gesture.panel_hidden();
        assert_eq!(gesture.drag(), None);
    }

    #[test]
    fn a_narrow_drag_saves_the_minimum_width() {
        let base = Instant::now();
        let w = world();
        let mut gesture = Gesture::new(base, false);
        gesture.entered(Area::Sensor, 540.0, base);
        gesture.pressed(Area::Sensor, (1919.0, 540.0), 540.0, &w, 0.0, base);
        gesture.moved((1750.0, 540.0), &w, base);
        assert_eq!(gesture.drag(), Some(169.0));
        match gesture.released((1750.0, 540.0), &w, base) {
            Finish::Open {
                width_fraction: Some(fraction),
                ..
            } => assert_eq!(fraction, 250.0 / 1920.0),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_click_that_never_moved_pulses_the_pill_and_does_not_open() {
        let base = Instant::now();
        let w = world();
        let mut gesture = Gesture::new(base, false);
        gesture.entered(Area::Sensor, 540.0, base);
        gesture.entered(Area::Pill, 540.0, base);
        gesture.pressed(Area::Pill, (1900.0, 540.0), 540.0, &w, 0.0, base);
        assert!(gesture.pill_pressed());
        assert_eq!(
            gesture.released((1900.0, 540.0), &w, ms(base, 80)),
            Finish::Nothing
        );
        assert!(gesture.hinting(ms(base, 90)));
        assert!(gesture.hint_strength(ms(base, 200)) > 0.0);
        assert!(gesture.handle_visible);
    }

    #[test]
    fn dragging_an_open_sidebar_starts_from_its_width() {
        let base = Instant::now();
        let mut w = world();
        w.opened = true;
        w.reveal = 1.0;
        w.panel_visible = true;
        let mut gesture = Gesture::new(base, false);
        gesture.entered(Area::Sensor, 540.0, base);
        gesture.pressed(Area::Sensor, (1344.0, 540.0), 540.0, &w, 1344.0, base);
        let press = *gesture.phase().press().expect("a press");
        assert_eq!(press.sensor_offset, 1344.0);
        assert!(press.started_open);
        gesture.moved((1244.0, 540.0), &w, base);
        assert_eq!(gesture.drag(), Some(576.0), "clamped at the widest");
        gesture.moved((1544.0, 540.0), &w, base);
        assert_eq!(gesture.drag(), Some(376.0));
    }

    #[test]
    fn a_cancelled_drag_of_an_open_sidebar_opens_it_again_at_its_old_size() {
        let base = Instant::now();
        let mut w = world();
        w.opened = true;
        w.reveal = 1.0;
        w.panel_visible = true;
        let mut gesture = Gesture::new(base, false);
        gesture.entered(Area::Sensor, 540.0, base);
        gesture.pressed(Area::Sensor, (1344.0, 540.0), 540.0, &w, 0.0, base);
        gesture.moved((1544.0, 540.0), &w, base);
        assert_eq!(
            gesture.cancelled(&w, base),
            Finish::Open {
                width_fraction: None,
                height_fraction: None
            }
        );
        assert_eq!(gesture.drag(), None);
    }

    #[test]
    fn the_top_edge_drags_down_and_keeps_the_pill_off_the_dock() {
        let base = Instant::now();
        let mut w = world();
        w.edge = Edge::Top;
        let mut gesture = Gesture::new(base, false);
        gesture.entered(Area::Sensor, 960.0, base);
        assert!(gesture.pill_allowed(&w));
        gesture.pressed(Area::Sensor, (960.0, 0.0), 960.0, &w, 0.0, base);
        gesture.moved((960.0, 500.0), &w, base);
        assert_eq!(gesture.drag(), Some(500.0));
        match gesture.released((960.0, 500.0), &w, base) {
            Finish::Open {
                height_fraction: Some(fraction),
                ..
            } => assert_eq!(fraction, 500.0 / 1080.0),
            other => panic!("{other:?}"),
        }
        // With the panel 960 px out, the 24 px pill would pass the top of the dock at 976.
        w.opened = true;
        w.panel_visible = true;
        w.reveal = 1.0;
        w.extent = 960.0;
        assert!(!gesture.pill_allowed(&w));
        w.dock = false;
        assert!(gesture.pill_allowed(&w));
    }

    #[test]
    fn the_pill_follows_the_pointer_only_after_it_moved_far() {
        let base = Instant::now();
        let w = world();
        let mut gesture = Gesture::new(base, false);
        gesture.entered(Area::Sensor, 400.0, base);
        gesture.advance(&w, ms(base, 300));
        gesture.advance(&w, ms(base, 600));
        assert!(gesture.pill_painted(ms(base, 600)));
        gesture.hovered(Area::Sensor, 450.0, ms(base, 600));
        assert!(!gesture.following_pointer, "50 px is under the 96");
        gesture.hovered(Area::Sensor, 520.0, ms(base, 610));
        assert!(gesture.following_pointer);
        assert_eq!(gesture.follow_position, 520.0);
    }

    #[test]
    fn a_fullscreen_window_ends_the_gesture_and_hides_the_pill() {
        let base = Instant::now();
        let mut w = world();
        let mut gesture = Gesture::new(base, false);
        gesture.entered(Area::Sensor, 540.0, base);
        gesture.pressed(Area::Sensor, (1919.0, 540.0), 540.0, &w, 0.0, base);
        gesture.moved((1500.0, 540.0), &w, base);
        gesture.fullscreen_began();
        w.fullscreen = true;
        assert!(!gesture.gesture_active() && !gesture.handle_visible);
        assert_eq!(gesture.drag(), None);
        assert!(!gesture.revealed(&w));
    }

    #[test]
    fn reduced_motion_shows_the_pill_at_once() {
        let base = Instant::now();
        let w = world();
        let mut gesture = Gesture::new(base, true);
        gesture.entered(Area::Sensor, 540.0, base);
        gesture.advance(&w, ms(base, 300));
        gesture.advance(&w, ms(base, 301));
        assert_eq!(gesture.pill(&w, ms(base, 301)).opacity, 1.0);
    }

    #[test]
    fn the_pill_grows_when_hovered_and_shrinks_when_pressed() {
        let base = Instant::now();
        let w = world();
        let mut gesture = Gesture::new(base, false);
        gesture.entered(Area::Sensor, 540.0, base);
        gesture.entered(Area::Pill, 540.0, base);
        let hovered = gesture.pill(&w, base);
        assert_eq!((hovered.thickness, hovered.length), (4.0, 48.0));
        gesture.pressed(Area::Pill, (1900.0, 540.0), 540.0, &w, 0.0, base);
        let down = gesture.pill(&w, base);
        assert_eq!((down.thickness, down.length), (5.0, 38.0));
        assert!(down.accent);
        gesture.exited(Area::Pill, base);
        assert_eq!(
            gesture.pill(&w, base).thickness,
            5.0,
            "still down while held"
        );
    }
}
