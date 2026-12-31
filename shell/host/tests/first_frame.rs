//! The first frame of a content that was dear to make is left to the next turn.
//!
//! Every native plugin runs on one thread, so a turn that builds a root and also lays it out and paints it keeps the other
//! plugins waiting for the sum. A turn that has used its slice by the time a pane has ticked draws that pane's frame in the
//! turn after (once: a content whose every tick is dear still gets its frames).
mod support;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_shell_host::{
    Anchor, Attach, Band, Caps, Content, Damage, Frame, Input, Size, SurfaceSpec,
};
use support::Rig;

const OUTPUT: u64 = 30;

/// Burns `by` of this thread's CPU time: what a dear tick spends.
fn burn(by: Duration) {
    let cpu = || {
        let now = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
        Duration::new(now.tv_sec.unsigned_abs(), now.tv_nsec.unsigned_abs() as u32)
    };
    let until = cpu() + by;
    while cpu() < until {
        std::hint::spin_loop();
    }
}

#[derive(Default)]
struct Log {
    ticks: usize,
    renders: usize,
}

struct Dear {
    log: Rc<RefCell<Log>>,
    cost: Duration,
    /// An instant already past while the content animates: it asks for a frame in every turn.
    due: Option<Instant>,
}

impl Content for Dear {
    fn resize(&mut self, _width: f64, _height: f64, _scale: f64, _caps: &Caps) {}

    fn input(&mut self, _input: &Input) {}

    fn tick(&mut self, _now: Instant) {
        self.log.borrow_mut().ticks += 1;
        burn(self.cost);
    }

    fn next_frame_due(&self) -> Option<Instant> {
        self.due
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        self.log.borrow_mut().renders += 1;
        frame.rows_mut().fill(255);
        Damage::full(frame)
    }
}

fn start(cost: Duration, animating: bool) -> (Rig, Rc<RefCell<Log>>) {
    let mut rig = Rig::new(&[(OUTPUT, "DP-1", (0.0, 0.0, 800.0, 600.0), 1.0)]);
    let due = animating.then_some(rig.now);
    let log = Rc::new(RefCell::new(Log::default()));
    let spec = SurfaceSpec::new(
        "dear",
        Band::Overlay,
        Anchor {
            top: true,
            right: true,
            bottom: true,
            left: true,
        },
        Size::default(),
    );
    let content_log = Rc::clone(&log);
    let factory: bingux_shell_host::Factory = Box::new(move |_: &Attach| {
        Box::new(Dear {
            log: Rc::clone(&content_log),
            cost,
            due,
        })
    });
    rig.shell.add_surface(spec, factory);
    // Started and not turned: the tests take the turns, to see what each one does.
    rig.shell.start(rig.now);
    rig.shell.stage().sync();
    (rig, log)
}

fn pump(rig: &mut Rig) {
    rig.shell.stage().sync();
    rig.shell.pump(rig.now);
    rig.shell.stage().sync();
}

#[test]
fn a_frame_after_a_tick_that_used_the_slice_is_drawn_by_the_next_turn() {
    let (mut rig, log) = start(Duration::from_millis(6), false);
    // Each turn's ticks and frames, from the turn that makes the surface: the root is made and ticked there.
    let mut turns = vec![(log.borrow().ticks, log.borrow().renders)];
    for _ in 0..6 {
        let (ticks, renders) = (log.borrow().ticks, log.borrow().renders);
        pump(&mut rig);
        turns.push((log.borrow().ticks - ticks, log.borrow().renders - renders));
    }
    let ticked_only = turns
        .iter()
        .position(|&(ticks, renders)| ticks > 0 && renders == 0)
        .unwrap_or_else(|| panic!("a turn ticked and drew nothing: {turns:?}"));
    assert!(
        turns
            .get(ticked_only + 1)
            .is_some_and(|&(_, renders)| renders > 0),
        "the frame follows in the next turn: {turns:?}"
    );
}

#[test]
fn a_content_whose_every_tick_is_dear_still_gets_its_frames() {
    let (mut rig, log) = start(Duration::from_millis(6), true);
    for _ in 0..12 {
        pump(&mut rig);
    }
    let log = log.borrow();
    assert!(
        log.renders >= 4,
        "a pane waits once, then is drawn: {} frames in 12 turns of {} ticks",
        log.renders,
        log.ticks
    );
}

#[test]
fn a_cheap_first_turn_draws_at_once() {
    let (mut rig, log) = start(Duration::ZERO, false);
    pump(&mut rig);
    assert!(
        log.borrow().renders > 0,
        "a turn that has not used its slice draws the frame it ticked"
    );
}
