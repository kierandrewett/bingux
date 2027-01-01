//! Contract tests: what a surface does to the compositor's tree, on Gnoblin's test compositor.
//!
//! These assert what pixels cannot show: the bands and places of nodes, the room reserved, the effects written, the keyboard
//! focus and grab a popup takes and gives back, the compositor-side motion, the input a content hears, and that an idle shell
//! writes nothing. The compositor applies the real write rules, so a write the schema refuses fails the test with its reason.
#![allow(clippy::type_complexity)]
mod support;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use bingux_shell_host::Stage as _;
use bingux_shell_host::stage::Level;
use bingux_shell_host::{
    Align, Anchor, Attach, Band, Blur, Border, Button, Caps, Content, Cursor, Curve, Damage, Edge,
    Frame, Handle, Input, Insets, Look, Margin, Motion, MountSpec, Nid, OutputInfo, Outputs,
    PopupMotion, PopupSpec, Rect, Rgba, Shadow, Side, Size, SurfaceSpec,
};
use gnoblin_testkit::compositor::ROOT;
use gnoblin_tree_client::tree_mirror::{EventFields, MirrorValue, TreeEvent, TreeIncoming, TxOp};
use support::{Rig, SEAT};

const DP1: u64 = 30;
const HDMI: u64 = 31;
const FRAME: Duration = Duration::from_millis(16);

/// What a probe content saw and what it will do next.
#[derive(Default)]
struct Seen {
    resizes: Vec<(f64, f64, f64, Caps)>,
    outputs: Vec<OutputInfo>,
    inputs: Vec<Input>,
    ticks: usize,
    renders: usize,
    ended: Vec<(String, bool)>,
    cursor: Cursor,
    /// What the next render reports as damaged; `None` is "nothing changed".
    damage: Option<Vec<[u32; 4]>>,
    /// A frame is due at this time without any input.
    due: Option<Instant>,
    /// A frame is due "now", as a content that is animating says it: the instant of each look.
    due_now: bool,
    /// The next render burns this much CPU time first, as a slow paint would.
    spin: Option<Duration>,
    /// Each time the content was told where its node is: the node, the output's connector, the node's origin, the number of
    /// paints so far.
    attached: Vec<(Nid, String, (f64, f64), usize)>,
    /// Whether the content wants the keyboard (a text field has the focus).
    keyboard: bool,
    /// The next tick panics.
    panic_in_tick: bool,
}

struct Probe {
    seen: Rc<RefCell<Seen>>,
    on_input: Option<Box<dyn FnMut(&Input)>>,
    /// Whether any input marks the whole picture damaged.
    reactive: bool,
    first: bool,
}

impl Probe {
    fn new(seen: &Rc<RefCell<Seen>>) -> Self {
        Self {
            seen: Rc::clone(seen),
            on_input: None,
            reactive: true,
            first: true,
        }
    }
}

impl Content for Probe {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        self.seen
            .borrow_mut()
            .resizes
            .push((width, height, scale, *caps));
        self.first = true;
    }

    fn output_changed(&mut self, output: &OutputInfo) {
        self.seen.borrow_mut().outputs.push(output.clone());
    }

    fn input(&mut self, input: &Input) {
        self.seen.borrow_mut().inputs.push(input.clone());
        if let Some(on_input) = self.on_input.as_mut() {
            on_input(input);
        }
        if self.reactive {
            self.seen.borrow_mut().damage = Some(vec![[0, 0, 2, 2]]);
        }
    }

    fn tick(&mut self, _now: Instant) {
        let panic = {
            let mut seen = self.seen.borrow_mut();
            seen.ticks += 1;
            std::mem::take(&mut seen.panic_in_tick)
        };
        assert!(!panic, "the probe was told to panic in its tick");
    }

    fn next_frame_due(&self) -> Option<Instant> {
        let seen = self.seen.borrow();
        if seen.due_now {
            return Some(Instant::now());
        }
        seen.due
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        let mut seen = self.seen.borrow_mut();
        seen.renders += 1;
        if let Some(spin) = seen.spin.take() {
            let until = Instant::now() + spin;
            while Instant::now() < until {
                std::hint::spin_loop();
            }
        }
        for pixel in frame.rows_mut().as_chunks_mut::<4>().0 {
            *pixel = [40, 40, 40, 255];
        }
        if std::mem::take(&mut self.first) {
            return Damage::full(frame);
        }
        if let Some(due) = seen.due {
            // A content that is animating names its next frame after it paints one.
            seen.due = Some(due + FRAME);
        }
        // An animation's frame is a change, whether or not an input said so.
        match seen.damage.take() {
            Some(rects) => Damage(rects),
            None if seen.due.is_some() => Damage(vec![[0, 0, 1, 1]]),
            None => Damage::none(),
        }
    }

    fn cursor(&self) -> Cursor {
        self.seen.borrow().cursor
    }

    fn motion_ended(&mut self, property: &str, completed: bool) {
        self.seen
            .borrow_mut()
            .ended
            .push((property.to_owned(), completed));
    }

    fn wants_keyboard(&self) -> bool {
        self.seen.borrow().keyboard
    }

    fn attached(&mut self, attach: &Attach) {
        let mut seen = self.seen.borrow_mut();
        let renders = seen.renders;
        seen.attached.push((
            attach.node,
            attach.output.connector.clone(),
            attach.origin,
            renders,
        ));
    }
}

fn probe_factory(seen: &Rc<RefCell<Seen>>) -> bingux_shell_host::Factory {
    let seen = Rc::clone(seen);
    Box::new(move |_: &Attach| Box::new(Probe::new(&seen)))
}

fn two_outputs() -> Rig {
    Rig::new(&[
        (DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0),
        (HDMI, "HDMI-A-1", (1920.0, 0.0, 1280.0, 720.0), 2.0),
    ])
}

fn bar_spec() -> SurfaceSpec {
    let mut spec = SurfaceSpec::new(
        "bar",
        Band::Top,
        Anchor::TOP_BAR,
        Size {
            width: 0,
            height: 32,
        },
    );
    spec.exclusive = Some(Edge::Top);
    spec
}

fn text(rig: &Rig, node: Nid, key: &str) -> String {
    match rig.comp.value(node.0, key) {
        Some(MirrorValue::Text(text)) => text,
        other => panic!("{key} of {node:?} is {other:?}"),
    }
}

fn rect_of(rig: &Rig, node: Nid) -> (f64, f64, f64, f64) {
    let n = |key| rig.comp.number(node.0, key);
    (n("x"), n("y"), n("width"), n("height"))
}

/// A popup card's rectangle in its layer's coordinates: the card's own place, with no group around it.
fn card_of(rig: &Rig, node: Nid) -> (f64, f64, f64, f64) {
    rect_of(rig, node)
}

fn picture(rig: &mut Rig, node: Nid) -> support::Written {
    rig.stage()
        .picture(node)
        .unwrap_or_else(|| panic!("no picture on {node:?}"))
}

fn reserve_of(rig: &Rig, output: u64) -> Vec<f64> {
    match rig.comp.value(output, "reserve") {
        Some(MirrorValue::List(list)) => list,
        None => Vec::new(),
        other => panic!("reserve is {other:?}"),
    }
}

fn effects_of(rig: &Rig, node: Nid) -> Vec<String> {
    match rig.comp.value(node.0, "effects") {
        Some(MirrorValue::Effects(list)) => list
            .iter()
            .map(|fx| {
                if fx.kind == "shadow" && fx.inset {
                    "inset-shadow".to_owned()
                } else {
                    fx.kind.clone()
                }
            })
            .collect(),
        None => Vec::new(),
        other => panic!("effects are {other:?}"),
    }
}

fn pointer(rig: &Rig, node: Nid, kind: &str, x: f64, y: f64, button: u64) {
    rig.comp.pointer(node.0, kind, x, y, button);
}

// ---- surfaces ----------------------------------------------------------------------------------------------------------

#[test]
fn a_bar_is_one_buffer_node_per_output_in_its_band_at_its_edge() {
    let mut rig = two_outputs();
    let seen = Rc::new(RefCell::new(Seen::default()));
    rig.shell.add_surface(bar_spec(), probe_factory(&seen));
    rig.start();

    let first = rig.node("bar DP-1");
    let second = rig.node("bar HDMI-A-1");
    assert_eq!(
        rig.comp.parent_of(first.0),
        Some(ROOT),
        "inserted into the tree"
    );
    assert_eq!(text(&rig, first, "band"), "top");
    assert_eq!(rect_of(&rig, first), (0.0, 0.0, 1920.0, 32.0));
    assert_eq!(
        rect_of(&rig, second),
        (1920.0, 0.0, 1280.0, 32.0),
        "placed on its own output"
    );
    assert_eq!(rig.comp.flag(first.0, "input"), Some(true));
    assert_eq!(rig.comp.ids_of_class("buffer").len(), 2);
    assert_eq!(rig.warnings(), Vec::<String>::new());
}

/// The plugin's entry is a turn every plugin that loads after it waits for: starting the shell reads the renderer and asks for a
/// turn, and the surfaces and their first pictures are made in the turns that follow.
#[test]
fn starting_the_shell_makes_no_surface_and_the_turns_after_it_make_them() {
    let mut rig = two_outputs();
    let seen = Rc::new(RefCell::new(Seen::default()));
    rig.shell.add_surface(bar_spec(), probe_factory(&seen));
    rig.shell.start(rig.now);
    rig.shell.stage().sync();
    assert!(
        rig.comp.ids_of_class("buffer").is_empty(),
        "no node is made inside the entry"
    );
    assert!(
        rig.shell.next_wake().is_some_and(|at| at <= rig.now),
        "the shell asks for a turn at once"
    );

    rig.turn();
    assert_eq!(
        rig.comp.ids_of_class("buffer").len(),
        2,
        "the first turn makes the surfaces"
    );
    rig.turn();
    let node = rig.node("bar DP-1");
    assert_eq!(picture(&mut rig, node).width, 1920);
    assert_eq!(rig.warnings(), Vec::<String>::new());
}

#[test]
fn the_picture_is_made_at_the_outputs_scale_and_a_resize_tells_the_content() {
    let mut rig = two_outputs();
    let seen = Rc::new(RefCell::new(Seen::default()));
    rig.shell.add_surface(bar_spec(), probe_factory(&seen));
    rig.start();

    let (first_node, second_node) = (rig.node("bar DP-1"), rig.node("bar HDMI-A-1"));
    let first = picture(&mut rig, first_node);
    assert_eq!((first.width, first.height), (1920, 32));
    let second = picture(&mut rig, second_node);
    assert_eq!(
        (second.width, second.height),
        (2560, 64),
        "1280x32 logical at scale 2"
    );
    assert!(
        second.damage.is_empty(),
        "the first picture is all of it: an empty list"
    );
    let resizes: Vec<(f64, f64, f64)> = seen
        .borrow()
        .resizes
        .iter()
        .map(|(w, h, s, _)| (*w, *h, *s))
        .collect();
    assert!(
        resizes.contains(&(1920.0, 32.0, 1.0)) && resizes.contains(&(1280.0, 32.0, 2.0)),
        "{resizes:?}"
    );
}

#[test]
fn bars_and_docks_reserve_room_summed_per_output() {
    let mut rig = two_outputs();
    let seen = Rc::new(RefCell::new(Seen::default()));
    rig.shell.add_surface(bar_spec(), probe_factory(&seen));
    let mut dock = SurfaceSpec::new(
        "dock",
        Band::Top,
        Anchor::BOTTOM,
        Size {
            width: 600,
            height: 64,
        },
    );
    dock.margin = Margin {
        bottom: 8,
        ..Margin::default()
    };
    dock.exclusive = Some(Edge::Bottom);
    dock.outputs = Outputs::Primary;
    let dock = rig.shell.add_surface(dock, probe_factory(&seen));
    rig.start();

    assert_eq!(
        reserve_of(&rig, DP1),
        [32.0, 0.0, 72.0, 0.0],
        "the bar's 32 on top, the dock's 64 and its margin below"
    );
    assert_eq!(
        reserve_of(&rig, HDMI),
        [32.0, 0.0, 0.0, 0.0],
        "the dock is on the primary output only"
    );
    assert_eq!(
        rect_of(&rig, rig.node("dock DP-1")),
        (660.0, 1008.0, 600.0, 64.0)
    );

    // A dock that hides gives its room back without leaving.
    rig.shell.handle().set_reserved(dock, Some(0));
    rig.turn();
    assert_eq!(reserve_of(&rig, DP1), [32.0, 0.0, 0.0, 0.0]);
    rig.shell.handle().set_reserved(dock, None);
    rig.turn();
    assert_eq!(reserve_of(&rig, DP1), [32.0, 0.0, 72.0, 0.0]);
}

#[test]
fn a_surface_that_changes_size_and_margin_moves_and_resizes_its_node_and_its_reserved_room_follows()
{
    let mut rig = two_outputs();
    let seen = Rc::new(RefCell::new(Seen::default()));
    let mut dock = SurfaceSpec::new(
        "dock",
        Band::Top,
        Anchor::BOTTOM,
        Size {
            width: 100,
            height: 64,
        },
    );
    dock.exclusive = Some(Edge::Bottom);
    dock.outputs = Outputs::Primary;
    let dock = rig.shell.add_surface(dock, probe_factory(&seen));
    rig.start();
    let node = rig.node("dock DP-1");
    assert_eq!(rect_of(&rig, node), (910.0, 1016.0, 100.0, 64.0));
    assert_eq!(reserve_of(&rig, DP1), [0.0, 0.0, 64.0, 0.0]);

    // Its row grew, and it moved up: the node is as wide as the new size and sits at the new margin.
    rig.shell.handle().set_surface(
        dock,
        Some(Size {
            width: 400,
            height: 64,
        }),
        Some(Margin {
            bottom: 8,
            ..Margin::default()
        }),
    );
    rig.turn();
    let resizes = seen.borrow().resizes.last().copied().expect("a resize");
    assert_eq!((resizes.0, resizes.1), (400.0, 64.0), "the content is told");
    assert_eq!(rect_of(&rig, node), (760.0, 1008.0, 400.0, 64.0));
    assert_eq!(
        reserve_of(&rig, DP1),
        [0.0, 0.0, 72.0, 0.0],
        "the room is the new height and margin"
    );
}

/// A sidebar's panel: anchored to the right edge, 300 wide, the height of the output, reserving its own width.
fn side_spec() -> SurfaceSpec {
    let mut spec = SurfaceSpec::new(
        "side",
        Band::Overlay,
        Anchor {
            top: true,
            bottom: true,
            right: true,
            left: false,
        },
        Size {
            width: 300,
            height: 0,
        },
    );
    spec.exclusive = Some(Edge::Right);
    spec.outputs = Outputs::Primary;
    spec.clip = Some(Margin::default());
    spec
}

fn visible_of(rig: &Rig, node: Nid) -> bool {
    !matches!(
        rig.comp.value(node.0, "visible"),
        Some(MirrorValue::Bool(false))
    )
}

#[test]
fn a_clipped_surface_sits_in_a_frame_that_clips_to_its_output_less_the_margin() {
    let mut rig = two_outputs();
    let seen = Rc::new(RefCell::new(Seen::default()));
    let mut spec = side_spec();
    spec.clip = Some(Margin {
        top: 32,
        ..Margin::default()
    });
    let origins: Rc<RefCell<Vec<(f64, f64)>>> = Rc::default();
    let made = Rc::clone(&origins);
    let mut probe = probe_factory(&seen);
    let side = rig.shell.add_surface(
        spec,
        Box::new(move |attach: &Attach| {
            made.borrow_mut().push(attach.origin);
            probe(attach)
        }),
    );
    rig.start();
    let node = rig.node("side DP-1");
    let frame = rig.node("side DP-1 frame");
    assert_eq!(
        rig.comp.parent_of(node.0),
        Some(frame.0),
        "the node is in the frame"
    );
    assert_eq!(
        rig.comp.value(frame.0, "clip"),
        Some(MirrorValue::Bool(true))
    );
    assert_eq!(
        text(&rig, frame, "band"),
        "overlay",
        "the frame holds the band"
    );
    assert_eq!(
        rect_of(&rig, frame),
        (0.0, 32.0, 1920.0, 1048.0),
        "the output less the margin"
    );
    assert_eq!(
        rect_of(&rig, node),
        (1620.0, -32.0, 300.0, 1080.0),
        "the node's place is in the frame's own pixels"
    );
    assert_eq!(
        origins.borrow().last().copied(),
        Some((1620.0, 0.0)),
        "a content's origin stays in global pixels"
    );

    // The margin moves: the frame follows and the node keeps its global place.
    rig.shell.handle().set_surface_clip(
        side,
        Margin {
            top: 0,
            left: 100,
            ..Margin::default()
        },
    );
    rig.turn();
    assert_eq!(rect_of(&rig, frame), (100.0, 0.0, 1820.0, 1080.0));
    assert_eq!(rect_of(&rig, node), (1520.0, 0.0, 300.0, 1080.0));
    assert!(rig.warnings().is_empty(), "{:?}", rig.warnings());
}

#[test]
fn a_surface_made_without_a_clip_has_no_frame_and_a_new_clip_changes_nothing() {
    let mut rig = two_outputs();
    let seen = Rc::new(RefCell::new(Seen::default()));
    let mut spec = side_spec();
    spec.clip = None;
    let side = rig.shell.add_surface(spec, probe_factory(&seen));
    rig.start();
    let node = rig.node("side DP-1");
    assert!(rig.comp.named("side DP-1 frame").is_none());
    let before = rect_of(&rig, node);
    rig.shell.handle().set_surface_clip(
        side,
        Margin {
            top: 40,
            ..Margin::default()
        },
    );
    rig.turn();
    assert_eq!(rect_of(&rig, node), before);
    assert!(rig.comp.named("side DP-1 frame").is_none());
}

#[test]
fn an_offset_moves_the_node_at_once_and_draws_nothing_again() {
    let mut rig = two_outputs();
    let seen = Rc::new(RefCell::new(Seen::default()));
    let side = rig.shell.add_surface(side_spec(), probe_factory(&seen));
    rig.start();
    let node = rig.node("side DP-1");
    let frame = rig.node("side DP-1 frame");
    assert_eq!(rect_of(&rig, node), (1620.0, 0.0, 300.0, 1080.0));
    let renders = seen.borrow().renders;
    let writes = rig.stage().picture_writes(node);
    let reserved = reserve_of(&rig, DP1);

    rig.shell.handle().set_surface_offset(side, (300.0, 0.0));
    rig.turn();
    assert_eq!(
        rect_of(&rig, node),
        (1920.0, 0.0, 300.0, 1080.0),
        "past the output's edge, where the frame clips it"
    );
    assert_eq!(rect_of(&rig, frame), (0.0, 0.0, 1920.0, 1080.0));
    rig.shell.handle().set_surface_offset(side, (120.0, -10.0));
    rig.turn();
    assert_eq!(rect_of(&rig, node), (1740.0, -10.0, 300.0, 1080.0));
    assert_eq!(
        seen.borrow().renders,
        renders,
        "the content was not painted"
    );
    assert_eq!(
        rig.stage().picture_writes(node),
        writes,
        "no picture written"
    );
    assert_eq!(
        reserve_of(&rig, DP1),
        reserved,
        "the room it reserves is the reserve call's"
    );

    // A node that moves for another reason keeps the offset.
    rig.shell.handle().set_surface(
        side,
        Some(Size {
            width: 200,
            height: 0,
        }),
        None,
    );
    rig.turn();
    assert_eq!(rect_of(&rig, node), (1840.0, -10.0, 200.0, 1080.0));
}

#[test]
fn a_surface_that_is_anchored_to_another_edge_moves_there_and_reserves_along_the_edge_it_is_given()
{
    let mut rig = two_outputs();
    let seen = Rc::new(RefCell::new(Seen::default()));
    let side = rig.shell.add_surface(side_spec(), probe_factory(&seen));
    rig.start();
    let node = rig.node("side DP-1");
    assert_eq!(reserve_of(&rig, DP1), [0.0, 300.0, 0.0, 0.0]);

    // The left edge: the node goes there, and what it reserves goes with it.
    let handle = rig.shell.handle();
    handle.set_surface_anchor(
        side,
        Anchor {
            top: true,
            bottom: true,
            left: true,
            right: false,
        },
    );
    handle.set_surface_exclusive(side, Some(Edge::Left));
    rig.turn();
    assert_eq!(rect_of(&rig, node), (0.0, 0.0, 300.0, 1080.0));
    assert_eq!(reserve_of(&rig, DP1), [0.0, 0.0, 0.0, 300.0]);

    // The top edge: wide, below a bar's room.
    handle.set_surface_anchor(
        side,
        Anchor {
            top: true,
            left: true,
            right: true,
            bottom: false,
        },
    );
    handle.set_surface(
        side,
        Some(Size {
            width: 0,
            height: 400,
        }),
        Some(Margin {
            top: 32,
            ..Margin::default()
        }),
    );
    handle.set_surface_exclusive(side, Some(Edge::Top));
    rig.turn();
    assert_eq!(rect_of(&rig, node), (0.0, 32.0, 1920.0, 400.0));
    assert_eq!(reserve_of(&rig, DP1), [432.0, 0.0, 0.0, 0.0]);

    // No edge: nothing is reserved.
    handle.set_surface_exclusive(side, None);
    rig.turn();
    assert_eq!(reserve_of(&rig, DP1), [0.0, 0.0, 0.0, 0.0]);
    assert!(rig.warnings().is_empty(), "{:?}", rig.warnings());
}

#[test]
fn a_hidden_surface_is_neither_drawn_nor_hit_and_comes_back_as_it_was() {
    let mut rig = two_outputs();
    let seen = Rc::new(RefCell::new(Seen::default()));
    let side = rig.shell.add_surface(side_spec(), probe_factory(&seen));
    let bar = rig.shell.add_surface(bar_spec(), probe_factory(&seen));
    rig.start();
    let (node, frame) = (rig.node("side DP-1"), rig.node("side DP-1 frame"));
    let bar_node = rig.node("bar DP-1");
    assert!(visible_of(&rig, frame));

    rig.shell.handle().set_surface_visible(side, false);
    rig.turn();
    assert!(!visible_of(&rig, frame), "the frame carries it");
    assert!(visible_of(&rig, bar_node), "another surface stays");
    let renders = seen.borrow().renders;
    rig.shell.handle().set_surface_visible(side, true);
    rig.turn();
    assert!(visible_of(&rig, frame));
    assert_eq!(
        seen.borrow().renders,
        renders,
        "what it showed is there again"
    );

    // A surface without a frame hides its own node.
    rig.shell.handle().set_surface_visible(bar, false);
    rig.turn();
    assert!(!visible_of(&rig, bar_node));
    assert!(visible_of(&rig, node));
}

#[test]
fn a_surface_made_while_hidden_starts_hidden() {
    let mut rig = two_outputs();
    let seen = Rc::new(RefCell::new(Seen::default()));
    let side = rig.shell.add_surface(side_spec(), probe_factory(&seen));
    rig.shell.handle().set_surface_visible(side, false);
    rig.start();
    rig.turn();
    let frame = rig.node("side DP-1 frame");
    assert!(!visible_of(&rig, frame));
    rig.shell.handle().set_surface_visible(side, true);
    rig.turn();
    assert!(visible_of(&rig, frame));
}

#[test]
fn a_press_on_the_surface_takes_the_keyboard_back_from_a_window_the_user_went_to() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    rig.comp.create_window(50, "Terminal", "foot");
    rig.comp.focus(50);
    let seen = Rc::new(RefCell::new(Seen::default()));
    seen.borrow_mut().keyboard = true;
    rig.shell.add_surface(side_spec(), probe_factory(&seen));
    rig.start();
    rig.turn();
    let node = rig.node("side DP-1");
    assert_eq!(
        rig.stage().focus(),
        Some(node),
        "the surface holds the keyboard"
    );

    // The user clicks the window: it has the focus, and the surface still wants the keyboard.
    rig.comp.focus(50);
    rig.turn();
    assert_eq!(
        rig.stage().focus(),
        Some(Nid(50)),
        "the user's choice stands"
    );

    // A press on the surface asks for the keyboard back.
    pointer(&rig, node, "press", 10.0, 10.0, 0x110);
    rig.turn();
    assert_eq!(rig.stage().focus(), Some(node));

    // A surface that no longer wants it does not take it back.
    seen.borrow_mut().keyboard = false;
    rig.turn();
    rig.comp.focus(50);
    rig.turn();
    pointer(&rig, node, "release", 10.0, 10.0, 0x110);
    pointer(&rig, node, "press", 10.0, 10.0, 0x110);
    rig.turn();
    assert_eq!(rig.stage().focus(), Some(Nid(50)));
}

#[test]
fn a_surface_that_keeps_to_the_desktop_area_moves_into_what_a_sidebar_leaves() {
    let mut rig = two_outputs();
    let seen = Rc::new(RefCell::new(Seen::default()));
    let mut bar = bar_spec();
    bar.inset = true;
    rig.shell.add_surface(bar, probe_factory(&seen));
    let mut osd = SurfaceSpec::new(
        "osd",
        Band::Overlay,
        Anchor::BOTTOM,
        Size {
            width: 360,
            height: 100,
        },
    );
    osd.margin.bottom = 120;
    osd.inset = true;
    rig.shell.add_surface(osd, probe_factory(&seen));
    // A surface that does not ask stays where it was.
    let mut plain = bar_spec();
    plain.name = "plain".to_owned();
    plain.exclusive = None;
    rig.shell.add_surface(plain, probe_factory(&seen));
    rig.start();
    let (bar, osd, plain) = (
        rig.node("bar DP-1"),
        rig.node("osd DP-1"),
        rig.node("plain DP-1"),
    );
    assert_eq!(rect_of(&rig, bar), (0.0, 0.0, 1920.0, 32.0));
    assert_eq!(rect_of(&rig, osd), (780.0, 860.0, 360.0, 100.0));

    // A sidebar of 576 covers the right: the bar is narrower and the card is centred in the rest.
    rig.shell.handle().set_output_insets(
        "DP-1",
        Insets {
            right: 576,
            corner: 36,
            ..Insets::default()
        },
    );
    rig.turn();
    assert_eq!(rect_of(&rig, bar), (0.0, 0.0, 1344.0, 32.0));
    assert_eq!(rect_of(&rig, osd), (492.0, 860.0, 360.0, 100.0));
    assert_eq!(rect_of(&rig, plain), (0.0, 0.0, 1920.0, 32.0));
    let resized = seen
        .borrow()
        .resizes
        .iter()
        .any(|r| (r.0, r.1) == (1344.0, 32.0));
    assert!(resized, "the content was told its new width");
    assert_eq!(
        rig.shell.handle().output_insets("DP-1").corner,
        36,
        "the surfaces that draw the join read its size"
    );
    assert_eq!(
        reserve_of(&rig, DP1),
        [32.0, 0.0, 0.0, 0.0],
        "the room reserved is the bar's own"
    );
    assert_eq!(
        rect_of(&rig, rig.node("bar HDMI-A-1")),
        (1920.0, 0.0, 1280.0, 32.0),
        "another output is not covered"
    );

    // The left side too, then it goes.
    rig.shell.handle().set_output_insets(
        "DP-1",
        Insets {
            left: 300,
            ..Insets::default()
        },
    );
    rig.turn();
    assert_eq!(rect_of(&rig, bar), (300.0, 0.0, 1620.0, 32.0));
    rig.shell
        .handle()
        .set_output_insets("DP-1", Insets::default());
    rig.turn();
    assert_eq!(rect_of(&rig, bar), (0.0, 0.0, 1920.0, 32.0));
    assert_eq!(rect_of(&rig, osd), (780.0, 860.0, 360.0, 100.0));
    assert!(rig.warnings().is_empty(), "{:?}", rig.warnings());
}

#[test]
fn a_surface_with_a_side_gap_is_cut_to_the_room_each_output_leaves_it() {
    let mut rig = two_outputs();
    let seen = Rc::new(RefCell::new(Seen::default()));
    let mut card = SurfaceSpec::new(
        "card",
        Band::Overlay,
        Anchor::BOTTOM,
        Size {
            width: 360,
            height: 100,
        },
    );
    card.inset = true;
    card.side_gap = 16;
    rig.shell.add_surface(card, probe_factory(&seen));
    rig.start();
    let (first, second) = (rig.node("card DP-1"), rig.node("card HDMI-A-1"));
    assert_eq!(rect_of(&rig, first), (780.0, 980.0, 360.0, 100.0));
    assert_eq!(rect_of(&rig, second), (2380.0, 620.0, 360.0, 100.0));

    // A sidebar leaves 320 px on the first output: the card there is 288 wide and centred in them; the other output is as it was.
    rig.shell.handle().set_output_insets(
        "DP-1",
        Insets {
            right: 1600,
            ..Insets::default()
        },
    );
    rig.turn();
    assert_eq!(rect_of(&rig, first), (16.0, 980.0, 288.0, 100.0));
    assert_eq!(rect_of(&rig, second), (2380.0, 620.0, 360.0, 100.0));
    let resized = seen
        .borrow()
        .resizes
        .iter()
        .any(|r| (r.0, r.1) == (288.0, 100.0));
    assert!(resized, "the content was told its narrower width");

    rig.shell
        .handle()
        .set_output_insets("DP-1", Insets::default());
    rig.turn();
    assert_eq!(rect_of(&rig, first), (780.0, 980.0, 360.0, 100.0));
    assert!(rig.warnings().is_empty(), "{:?}", rig.warnings());
}

#[test]
fn a_content_can_keep_the_pointer_and_give_it_back() {
    let mut rig = two_outputs();
    let seen = Rc::new(RefCell::new(Seen::default()));
    rig.shell.add_surface(bar_spec(), probe_factory(&seen));
    rig.start();
    let node = rig.node("bar DP-1");
    assert!(rig.comp.claimed().is_empty());

    rig.shell.handle().grab_pointer(node);
    rig.turn();
    assert_eq!(rig.comp.claimed(), ["pointer"], "one pointer grab");
    assert_eq!(
        rig.comp.borrow().claims[0].second,
        i64::try_from(node.0).expect("an id"),
        "for the surface's node"
    );

    // Asking again for the same node holds the one grab.
    rig.shell.handle().grab_pointer(node);
    rig.turn();
    assert_eq!(rig.comp.claimed(), ["pointer"]);

    rig.shell.handle().release_pointer();
    rig.turn();
    assert!(rig.comp.claimed().is_empty(), "given back");
}

#[test]
fn an_output_that_appears_gets_its_node_after_the_settle_and_one_that_goes_loses_it() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let seen = Rc::new(RefCell::new(Seen::default()));
    rig.shell.add_surface(bar_spec(), probe_factory(&seen));
    rig.start();
    assert!(rig.comp.named("bar HDMI-A-1").is_none());

    rig.comp
        .create_screen(HDMI, "HDMI-A-1", (1920.0, 0.0, 1280.0, 720.0), false);
    rig.turn();
    assert!(
        rig.comp.named("bar HDMI-A-1").is_none(),
        "a burst is waited out before the nodes follow it"
    );
    assert!(
        rig.shell.next_wake().is_some(),
        "and the shell says when to come back"
    );
    rig.advance(Duration::from_millis(31));
    let node = rig.node("bar HDMI-A-1");
    assert_eq!(rect_of(&rig, node), (1920.0, 0.0, 1280.0, 32.0));
    assert_eq!(
        reserve_of(&rig, HDMI),
        [32.0, 0.0, 0.0, 0.0],
        "the new output's room is reserved too"
    );

    rig.comp.destroy(HDMI);
    rig.turn();
    rig.advance(Duration::from_millis(31));
    assert!(
        rig.comp.named("bar HDMI-A-1").is_none(),
        "the node goes with its output"
    );
    assert!(rig.comp.named("bar DP-1").is_some());
    assert_eq!(rig.warnings(), Vec::<String>::new());
}

#[test]
fn a_burst_of_output_changes_moves_the_node_once() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let seen = Rc::new(RefCell::new(Seen::default()));
    rig.shell.add_surface(bar_spec(), probe_factory(&seen));
    rig.start();
    let node = rig.node("bar DP-1");
    rig.comp.clear_sent();

    // A mode switch resizes, rescales and moves the output in three batches.
    rig.comp
        .external_set(DP1, "width", MirrorValue::Double(1280.0));
    rig.turn();
    rig.advance(Duration::from_millis(10));
    rig.comp
        .external_set(DP1, "effective_scale", MirrorValue::Double(2.0));
    rig.advance(Duration::from_millis(10));
    rig.comp.external_set(DP1, "x", MirrorValue::Double(100.0));
    rig.advance(Duration::from_millis(9));
    assert_eq!(
        rect_of(&rig, node),
        (0.0, 0.0, 1920.0, 32.0),
        "29 ms after the first change nothing has moved"
    );
    rig.advance(Duration::from_millis(5));
    assert_eq!(rect_of(&rig, node), (100.0, 0.0, 1280.0, 32.0));
    let writes = rig
        .stage()
        .comp
        .sets_of(node.0)
        .iter()
        .filter(|key| *key == "width")
        .count();
    assert_eq!(writes, 1, "one write of the new width, not one per change");
    let size = picture(&mut rig, node);
    assert_eq!(
        (size.width, size.height),
        (2560, 64),
        "repainted at the new scale"
    );
}

#[test]
fn a_content_is_told_once_when_its_output_changes_after_it_was_made() {
    let mut rig = Rig::new(&[
        (DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0),
        (HDMI, "HDMI-A-1", (1920.0, 0.0, 1280.0, 720.0), 1.0),
    ]);
    let seen = Rc::new(RefCell::new(Seen::default()));
    rig.shell.add_surface(bar_spec(), probe_factory(&seen));
    rig.start();
    assert!(
        seen.borrow().outputs.is_empty(),
        "a content made on an output has it in its Attach, and is not told again: {:?}",
        seen.borrow().outputs
    );

    // A mode switch resizes and rescales the output in two batches, as a burst: the content hears the settled output once.
    rig.comp
        .external_set(DP1, "width", MirrorValue::Double(1280.0));
    rig.turn();
    rig.advance(Duration::from_millis(10));
    rig.comp
        .external_set(DP1, "effective_scale", MirrorValue::Double(2.0));
    rig.advance(Duration::from_millis(9));
    assert!(
        seen.borrow().outputs.is_empty(),
        "nothing is told before the settle"
    );
    rig.advance(Duration::from_millis(30));
    {
        let seen = seen.borrow();
        assert_eq!(seen.outputs.len(), 1, "{:?}", seen.outputs);
        let output = &seen.outputs[0];
        assert_eq!(output.connector, "DP-1");
        assert_eq!((output.width, output.height), (1280.0, 1080.0));
        assert_eq!(output.scale, 2.0);
    }

    // The other output did not change and is not told; an idle shell tells nobody.
    rig.advance(Duration::from_millis(500));
    assert_eq!(seen.borrow().outputs.len(), 1);

    // The content is painted afterwards, so it can show what it did with the news.
    let renders = seen.borrow().renders;
    rig.comp
        .external_set(DP1, "height", MirrorValue::Double(720.0));
    rig.turn();
    rig.advance(Duration::from_millis(40));
    assert_eq!(seen.borrow().outputs.len(), 2);
    assert!(
        seen.borrow().renders > renders,
        "the host asks for a frame after the news"
    );
}

#[test]
fn a_supersampled_output_is_drawn_at_the_scale_clients_are_told_not_the_users() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 800.0, 600.0), 2.0)]);
    let seen = Rc::new(RefCell::new(Seen::default()));
    rig.shell.add_surface(bar_spec(), probe_factory(&seen));
    rig.start();
    let node = rig.node("bar DP-1");
    assert_eq!(picture(&mut rig, node).width, 1600);

    // The user's scale stays 2. A supersample factor of 2 composes the output at 4, which is what clients are told, so
    // a picture made at 2 would be stretched to twice its size before the average-down and show soft.
    rig.comp
        .external_set(DP1, "supersample", MirrorValue::Double(2.0));
    rig.comp
        .external_set(DP1, "effective_scale", MirrorValue::Double(4.0));
    rig.turn();
    rig.advance(Duration::from_millis(31));
    let after = picture(&mut rig, node);
    assert_eq!(
        (after.width, after.height),
        (3200, 128),
        "repainted at the scale the output composes at"
    );
    assert_eq!(
        seen.borrow().resizes.last().map(|(_, _, scale, _)| *scale),
        Some(4.0)
    );
    assert_eq!(
        seen.borrow().outputs.last().map(|output| output.scale),
        Some(4.0),
        "a content hears the scale to draw at"
    );
}

#[test]
fn a_node_whose_buffer_scale_the_compositor_raises_is_repainted_sharper() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let seen = Rc::new(RefCell::new(Seen::default()));
    rig.shell.add_surface(bar_spec(), probe_factory(&seen));
    rig.start();
    let node = rig.node("bar DP-1");
    assert_eq!(picture(&mut rig, node).width, 1920);

    // The node sits on a second output of scale 1.5 too: the compositor publishes the largest.
    rig.comp
        .external_set(node.0, "buffer_scale", MirrorValue::Double(1.5));
    rig.turn();
    rig.advance(Duration::from_millis(31));
    let after = picture(&mut rig, node);
    assert_eq!((after.width, after.height), (2880, 48));
    assert_eq!(
        seen.borrow().resizes.last().map(|(_, _, scale, _)| *scale),
        Some(1.5)
    );
}

#[test]
fn a_picture_over_the_trees_limits_is_made_smaller_not_refused() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 7680.0, 4320.0), 2.0)]);
    let seen = Rc::new(RefCell::new(Seen::default()));
    rig.shell.add_surface(bar_spec(), probe_factory(&seen));
    rig.start();
    let node = rig.node("bar DP-1");
    let written = picture(&mut rig, node);
    assert!(written.width <= 8192 && written.width > 7000, "{written:?}");
    assert_eq!(rig.warnings(), Vec::<String>::new());
    let (_, _, scale, _) = seen.borrow().resizes.last().copied().expect("a resize");
    assert!(
        scale < 2.0,
        "the content paints at the scale it really has: {scale}"
    );
}

// ---- effects ----------------------------------------------------------------------------------------------------------

fn card_look() -> Look {
    let black = Rgba::new(0, 0, 0, 100);
    Look {
        radius: 12.0,
        background: Some(Rgba::new(30, 30, 34, 200)),
        shadows: vec![
            Shadow {
                offset_x: 0.0,
                offset_y: 4.0,
                blur: 16.0,
                spread: 0.0,
                colour: black,
                inset: false,
            },
            Shadow {
                offset_x: 0.0,
                offset_y: 1.0,
                blur: 0.0,
                spread: 0.0,
                colour: black,
                inset: true,
            },
        ],
        borders: vec![Border {
            width: 1.0,
            offset: 0.0,
            colour: black,
            inset: true,
        }],
        blur: Some(Blur::default()),
    }
}

#[test]
fn corners_shadows_borders_and_blur_are_node_effects_in_paint_order() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let seen = Rc::new(RefCell::new(Seen::default()));
    let mut spec = bar_spec();
    spec.look = card_look();
    rig.shell.add_surface(spec, probe_factory(&seen));
    rig.start();
    let node = rig.node("bar DP-1");

    assert_eq!(rig.comp.number(node.0, "corner_radius"), 12.0);
    assert_eq!(
        effects_of(&rig, node),
        ["shadow", "program", "background", "inset-shadow", "border"]
    );
    let Some(MirrorValue::Effects(list)) = rig.comp.value(node.0, "effects") else {
        panic!("effects");
    };
    let blur = list
        .iter()
        .find(|fx| fx.kind == "program")
        .expect("the blur");
    let shape: Vec<(&str, u64)> = blur
        .program
        .iter()
        .map(|pass| (pass.first.as_str(), pass.downscale))
        .collect();
    assert_eq!(
        shape[0],
        ("backdrop", 2),
        "the first pass reads the backdrop, at half resolution"
    );
    assert_eq!(
        shape.last(),
        Some(&("pass:7", 1)),
        "the resolve is at full resolution"
    );
    assert_eq!(blur.program.len(), 9, "gnoblin::blur plan for the defaults");
    assert_eq!(blur.pad, 58.0);
    assert!(
        blur.program
            .last()
            .is_some_and(|pass| pass.source.contains("fn pcg("))
    );
}

#[test]
fn a_renderer_without_programs_gets_no_blur_and_the_content_is_told_to_go_flat() {
    let mut rig = Rig::with_kinds(
        &[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)],
        &support::SOFTWARE_KINDS,
    );
    let seen = Rc::new(RefCell::new(Seen::default()));
    let mut spec = bar_spec();
    spec.look = card_look();
    rig.shell.add_surface(spec, probe_factory(&seen));
    rig.start();
    let node = rig.node("bar DP-1");

    assert_eq!(
        effects_of(&rig, node),
        ["shadow", "background", "inset-shadow", "border"],
        "no program on the software renderer"
    );
    let caps = seen
        .borrow()
        .resizes
        .last()
        .map(|(_, _, _, caps)| *caps)
        .expect("a resize");
    assert!(
        !caps.program,
        "the content learns it, and uses its flat palette"
    );
    assert_eq!(
        rig.comp.value(node.0, "skipped"),
        None,
        "nothing is sent that the renderer would have to skip"
    );
}

#[test]
fn a_look_can_be_replaced_while_the_surface_is_up() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let seen = Rc::new(RefCell::new(Seen::default()));
    rig.shell.add_surface(bar_spec(), probe_factory(&seen));
    rig.start();
    let node = rig.node("bar DP-1");
    assert!(effects_of(&rig, node).is_empty());
    rig.shell.handle().set_look(node, card_look());
    rig.turn();
    assert_eq!(effects_of(&rig, node).len(), 5);
}

// ---- motion -----------------------------------------------------------------------------------------------------------

fn timed_sets(rig: &Rig, node: Nid, key: &str) -> Vec<(f64, f64, Vec<f64>)> {
    rig.comp
        .ops()
        .into_iter()
        .filter_map(|op| match op {
            TxOp::Set {
                node: n,
                key: k,
                value: MirrorValue::Double(to),
                seconds: Some(seconds),
                samples,
                ..
            } if n == node.0 && k == key => Some((to, seconds, samples.unwrap_or_default())),
            _ => None,
        })
        .collect()
}

#[test]
fn a_motion_is_a_timed_write_along_the_sampled_curve_and_its_end_reaches_the_content() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let seen = Rc::new(RefCell::new(Seen::default()));
    rig.shell.add_surface(bar_spec(), probe_factory(&seen));
    rig.start();
    let node = rig.node("bar DP-1");
    rig.comp.clear_sent();

    rig.shell.handle().animate(
        node,
        Motion {
            property: "y",
            to: -32.0,
            seconds: 0.2,
            delay: 0.0,
            curve: Curve::OUT_BACK,
        },
    );
    rig.turn();
    let sets = timed_sets(&rig, node, "y");
    assert_eq!(sets.len(), 1, "{sets:?}");
    let (to, seconds, samples) = &sets[0];
    assert_eq!((*to, *seconds), (-32.0, 0.2));
    assert_eq!(samples.first(), Some(&0.0));
    assert_eq!(samples.last(), Some(&1.0));
    assert!(
        samples.len() >= 9,
        "sampled finely enough for 200 ms: {}",
        samples.len()
    );
    assert!(
        samples.iter().any(|sample| *sample > 1.05),
        "OutBack overshoots: {samples:?}"
    );
    assert_eq!(rig.warnings(), Vec::<String>::new());

    rig.comp.track_ended(node.0, "y", true, None);
    rig.turn();
    assert_eq!(seen.borrow().ended, [("y".to_owned(), true)]);
}

// ---- input ------------------------------------------------------------------------------------------------------------

#[test]
fn pointer_scroll_and_touch_reach_the_content_in_its_own_coordinates() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let seen = Rc::new(RefCell::new(Seen::default()));
    rig.shell.add_surface(bar_spec(), probe_factory(&seen));
    rig.start();
    let node = rig.node("bar DP-1");

    pointer(&rig, node, "enter", 10.0, 5.0, 0);
    pointer(&rig, node, "motion", 12.0, 6.0, 0);
    pointer(&rig, node, "press", 12.0, 6.0, 0x110);
    pointer(&rig, node, "release", 12.0, 6.0, 0x110);
    rig.comp.push(TreeIncoming::Event(TreeEvent {
        frame: 0,
        seq: 0,
        node: node.0,
        kind: "scroll".to_owned(),
        fields: EventFields {
            x: 12.0,
            y: 6.0,
            dx: 0.0,
            dy: -15.0,
            ..EventFields::default()
        },
    }));
    pointer(&rig, node, "touch_down", 40.0, 8.0, 3);
    pointer(&rig, node, "touch_up", 40.0, 8.0, 3);
    pointer(&rig, node, "leave", 0.0, 0.0, 0);
    rig.turn();

    let inputs = seen.borrow().inputs.clone();
    assert_eq!(inputs[0], Input::PointerEnter { x: 10.0, y: 5.0 });
    assert_eq!(inputs[1], Input::PointerMove { x: 12.0, y: 6.0 });
    assert_eq!(
        inputs[2],
        Input::PointerButton {
            x: 12.0,
            y: 6.0,
            button: Button::Left,
            pressed: true
        }
    );
    assert_eq!(
        inputs[3],
        Input::PointerButton {
            x: 12.0,
            y: 6.0,
            button: Button::Left,
            pressed: false
        }
    );
    assert_eq!(
        inputs[4],
        Input::Scroll {
            x: 12.0,
            y: 6.0,
            dx: 0.0,
            dy: -15.0
        }
    );
    assert!(
        matches!(inputs[5], Input::Touch { id: 3, x, .. } if x == 40.0),
        "{:?}",
        inputs[5]
    );
    assert_eq!(inputs.len(), 8);
}

#[test]
fn the_cursor_follows_the_content_under_the_pointer_and_is_given_back_on_leave() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let seen = Rc::new(RefCell::new(Seen::default()));
    rig.shell.add_surface(bar_spec(), probe_factory(&seen));
    rig.start();
    let node = rig.node("bar DP-1");
    let shape = |rig: &Rig| match rig.comp.value(SEAT, "cursor_shape") {
        Some(MirrorValue::Text(text)) => text,
        other => panic!("cursor_shape is {other:?}"),
    };

    pointer(&rig, node, "enter", 1.0, 1.0, 0);
    rig.turn();
    assert_eq!(shape(&rig), "default");
    seen.borrow_mut().cursor = Cursor::Pointer;
    pointer(&rig, node, "motion", 2.0, 1.0, 0);
    rig.turn();
    assert_eq!(shape(&rig), "pointer");
    pointer(&rig, node, "leave", 0.0, 0.0, 0);
    rig.turn();
    assert_eq!(
        shape(&rig),
        "",
        "an empty name gives the cursor back to what is under the pointer"
    );
}

#[test]
fn a_held_key_repeats_on_the_hosts_schedule_and_modifiers_are_tracked() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let seen = Rc::new(RefCell::new(Seen::default()));
    let handle = rig.shell.handle();
    let opened = Rc::new(RefCell::new(None));
    let slot = Rc::clone(&opened);
    let make = Rc::clone(&seen);
    rig.shell.add_surface(
        bar_spec(),
        Box::new(move |_: &Attach| {
            let mut probe = Probe::new(&make);
            let (handle, slot, make) = (handle.clone(), Rc::clone(&slot), Rc::clone(&make));
            probe.on_input = Some(Box::new(move |input| {
                if matches!(input, Input::PointerButton { pressed: true, .. }) {
                    let mut spec =
                        PopupSpec::new("menu", Rect::new(0.0, 0.0, 50.0, 32.0), (200.0, 100.0));
                    spec.close_on_escape = true;
                    *slot.borrow_mut() = Some(handle.open_popup(spec, Box::new(Probe::new(&make))));
                }
            }));
            Box::new(probe)
        }),
    );
    rig.start();
    let bar = rig.node("bar DP-1");
    pointer(&rig, bar, "press", 5.0, 5.0, 0x110);
    rig.turn();
    let popup = rig
        .shell
        .popup_node(opened.borrow().expect("a popup id"))
        .expect("the popup's node");
    assert_eq!(rig.stage().focus(), Some(popup), "keys go to the popup");

    rig.comp.key(popup.0, "Control_L", "", true);
    rig.comp.key(popup.0, "a", "a", true);
    rig.turn();
    seen.borrow_mut().inputs.clear();
    rig.advance(Duration::from_millis(499));
    assert!(
        seen.borrow().inputs.is_empty(),
        "no repeat before the delay"
    );
    rig.advance(Duration::from_millis(2));
    let repeats: Vec<Input> = seen.borrow().inputs.clone();
    assert_eq!(repeats.len(), 1, "{repeats:?}");
    let Input::Key {
        key,
        repeat: true,
        pressed: true,
        modifiers,
        ..
    } = &repeats[0]
    else {
        panic!("{repeats:?}");
    };
    assert_eq!(key, "a");
    assert!(modifiers.ctrl, "the modifier is carried by the repeat");
    rig.comp.key(popup.0, "a", "a", false);
    rig.turn();
    seen.borrow_mut().inputs.clear();
    rig.advance(Duration::from_secs(2));
    assert!(
        seen.borrow().inputs.is_empty(),
        "releasing the key ends the repeat"
    );
    assert_eq!(rig.shell.next_wake(), None);
}

// ---- popups -----------------------------------------------------------------------------------------------------------

struct Popups {
    rig: Rig,
    bar: Nid,
    window: u64,
    opened: Rc<RefCell<Option<bingux_shell_host::PopupId>>>,
    seen: Rc<RefCell<Seen>>,
}

fn with_popup(spec: impl Fn() -> PopupSpec + 'static) -> Popups {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let window = 50;
    rig.comp.create_window(window, "Terminal", "foot");
    rig.comp.focus(window);
    let seen = Rc::new(RefCell::new(Seen::default()));
    let opened = Rc::new(RefCell::new(None));
    let (handle_slot, seen_for_factory) = (Rc::clone(&opened), Rc::clone(&seen));
    rig.shell.add_surface(
        bar_spec(),
        Box::new(move |attach: &Attach| {
            let mut probe = Probe::new(&seen_for_factory);
            let handle: Handle = attach.handle.clone();
            let (slot, popup_seen) = (Rc::clone(&handle_slot), Rc::clone(&seen_for_factory));
            let popup = spec();
            probe.on_input = Some(Box::new(move |input| {
                if matches!(input, Input::PointerButton { pressed: true, .. }) {
                    let content = Box::new(Probe::new(&popup_seen));
                    *slot.borrow_mut() = Some(handle.open_popup(popup.clone(), content));
                }
            }));
            Box::new(probe)
        }),
    );
    rig.start();
    rig.turn();
    let bar = rig.node("bar DP-1");
    Popups {
        rig,
        bar,
        window,
        opened,
        seen,
    }
}

fn plain_popup() -> PopupSpec {
    let mut spec = PopupSpec::new("menu", Rect::new(100.0, 4.0, 80.0, 24.0), (300.0, 200.0));
    spec.gap = 4.0;
    spec
}

impl Popups {
    fn open(&mut self) -> (bingux_shell_host::PopupId, Nid) {
        pointer(&self.rig, self.bar, "press", 5.0, 5.0, 0x110);
        self.rig.turn();
        let id = self.opened.borrow().expect("a popup id");
        let node = self.rig.shell.popup_node(id).expect("the popup's node");
        (id, node)
    }

    fn layer(&self) -> Option<Nid> {
        self.rig.comp.named("bingux-popups DP-1").map(Nid)
    }
}

#[test]
fn the_keyboard_moves_to_another_popup_of_the_plugin_on_request_and_back_when_it_closes() {
    // A toolbar's Tab reaches its close card: the card takes no keyboard of its own accord.
    let mut popups = with_popup(plain_popup);
    let (_, first) = popups.open();
    let mut spec = plain_popup();
    spec.keyboard = false;
    let other = popups
        .rig
        .shell
        .handle()
        .open_popup(spec, Box::new(Probe::new(&popups.seen)));
    popups.rig.turn();
    let second = popups.rig.shell.popup_node(other).expect("the card's node");
    assert_eq!(popups.rig.stage().focus(), Some(first), "the first has it");

    popups.rig.shell.handle().focus_popup(other);
    popups.rig.turn();
    assert_eq!(popups.rig.stage().focus(), Some(second), "the card has it");

    popups.rig.shell.handle().close_popup(other);
    popups.rig.turn();
    assert_ne!(popups.rig.stage().focus(), Some(second));
    assert_eq!(popups.rig.warnings(), Vec::<String>::new());
}

#[test]
fn the_content_of_a_popup_can_keep_the_pointer_and_give_it_back() {
    let mut popups = with_popup(plain_popup);
    let (id, node) = popups.open();
    let rig = &mut popups.rig;
    assert!(rig.comp.claimed().is_empty());

    rig.shell.handle().grab_popup_pointer(id);
    rig.turn();
    assert_eq!(rig.comp.claimed(), ["pointer"], "one pointer grab");
    assert_eq!(
        rig.comp.borrow().claims[0].second,
        i64::try_from(node.0).expect("an id"),
        "for the popup's node"
    );

    rig.shell.handle().release_pointer();
    rig.turn();
    assert!(rig.comp.claimed().is_empty(), "given back");

    rig.shell.handle().close_popup(id);
    rig.turn();
    rig.shell.handle().grab_popup_pointer(id);
    rig.turn();
    assert!(
        rig.comp.claimed().is_empty(),
        "a popup that is not open is not grabbed"
    );
}

#[test]
fn a_popup_is_a_node_over_an_outside_click_catcher_at_the_overlay_band() {
    let mut popups = with_popup(plain_popup);
    assert!(
        popups.layer().is_none(),
        "no catcher while no popup is open"
    );
    let (id, node) = popups.open();
    let rig = &mut popups.rig;

    let layer = Nid(rig
        .comp
        .named("bingux-popups DP-1")
        .expect("the catcher layer"));
    assert_eq!(text(rig, layer, "band"), "overlay");
    assert_eq!(text(rig, layer, "input_mode"), "capture");
    assert_eq!(
        rect_of(rig, layer),
        (0.0, 0.0, 1920.0, 1080.0),
        "the layer covers the output"
    );
    let catcher = Nid(rig
        .comp
        .named("bingux-popups-catcher DP-1")
        .expect("the catcher"));
    assert_eq!(rig.comp.parent_of(catcher.0), Some(layer.0));
    assert_eq!(rect_of(rig, catcher), (0.0, 0.0, 1920.0, 1080.0));
    assert_eq!(
        rig.comp.parent_of(node.0),
        Some(layer.0),
        "the popup's card is a child of the layer, over the catcher"
    );
    let children = rig.comp.children(layer.0);
    assert_eq!(children, [catcher.0, node.0], "stacked after the catcher");
    assert!(
        rig.comp.children(node.0).is_empty(),
        "and nothing wraps it: its place, slide and zoom are its own"
    );
    assert_eq!(
        card_of(rig, node),
        (100.0, 32.0, 300.0, 200.0),
        "below its anchor, 4 px away, in the layer's coordinates"
    );
    assert_eq!(
        rig.shell.popup_rect(id),
        Some(Rect::new(100.0, 32.0, 300.0, 200.0))
    );
    let written = picture(rig, node);
    assert_eq!(
        (written.width, written.height),
        (300, 200),
        "tight to the card"
    );
    assert_eq!(rig.warnings(), Vec::<String>::new());
}

#[test]
fn a_card_that_takes_no_input_lets_the_pointer_through_and_one_that_does_not_ask_takes_it() {
    for (input, expected) in [(false, Some(false)), (true, None)] {
        let mut popups = with_popup(move || {
            let mut spec = plain_popup();
            spec.free = true;
            spec.keyboard = false;
            spec.input = input;
            spec
        });
        let (_, node) = popups.open();
        let got = popups.rig.comp.value(node.0, "input");
        match expected {
            Some(false) => assert!(
                matches!(got, Some(MirrorValue::Bool(false))),
                "input off: {got:?}"
            ),
            _ => assert!(
                !matches!(got, Some(MirrorValue::Bool(false))),
                "input on: {got:?}"
            ),
        }
        assert_eq!(popups.rig.warnings(), Vec::<String>::new());
    }
}

#[test]
fn the_layer_of_free_cards_takes_no_pointer_so_the_pointer_reaches_what_is_under_and_beside_a_card()
{
    // The layer covers the whole output. The pick skips a node whose `input` is off and still tests its children, so with the
    // layer's own input off a card that asks for none is the only thing in it that could take the pointer, and it takes none
    // either; a card that asks for input is still hit on its own rectangle.
    for card_input in [false, true] {
        let mut popups = with_popup(move || {
            let mut spec = plain_popup();
            spec.free = true;
            spec.keyboard = false;
            spec.input = card_input;
            spec
        });
        let (_, node) = popups.open();
        let rig = &popups.rig;
        let layer = rig.comp.named("bingux-cards DP-1").expect("the card layer");
        assert_eq!(
            rect_of(rig, Nid(layer)),
            (0.0, 0.0, 1920.0, 1080.0),
            "the layer covers the output"
        );
        assert!(
            matches!(
                rig.comp.value(layer, "input"),
                Some(MirrorValue::Bool(false))
            ),
            "the layer takes no pointer: {:?}",
            rig.comp.value(layer, "input")
        );
        assert_eq!(rig.comp.parent_of(node.0), Some(layer));
        assert!(
            rig.comp.named("bingux-popups-catcher DP-1").is_none(),
            "no catcher: a click beside a card goes through"
        );
        assert_eq!(rig.warnings(), Vec::<String>::new());
    }
}

#[test]
fn a_popup_takes_the_keyboard_and_escape_gives_it_back() {
    let mut popups = with_popup(plain_popup);
    let (_, node) = popups.open();
    let window = popups.window;
    let rig = &mut popups.rig;
    assert_eq!(rig.stage().focus(), Some(node));

    rig.comp.key(node.0, "Escape", "", true);
    rig.comp.key(node.0, "Escape", "", false);
    rig.turn();
    assert!(!rig.comp.exists(node.0), "the popup is gone");
    assert!(
        rig.comp.named("bingux-popups DP-1").is_none(),
        "and its layer with it"
    );
    assert_eq!(
        rig.stage().focus(),
        Some(Nid(window)),
        "the window that had the keyboard has it again"
    );
    assert!(rig.shell.open_popups().is_empty());
    let escape_heard = popups
        .seen
        .borrow()
        .inputs
        .iter()
        .any(|input| matches!(input, Input::Key { key, .. } if key == "Escape"));
    assert!(
        escape_heard,
        "the content heard Escape before the host closed it"
    );
}

#[test]
fn a_click_outside_closes_every_popup_and_a_click_on_one_does_not() {
    let mut popups = with_popup(plain_popup);
    let (_, node) = popups.open();
    let rig = &mut popups.rig;
    pointer(rig, node, "press", 10.0, 10.0, 0x110);
    pointer(rig, node, "release", 10.0, 10.0, 0x110);
    rig.turn();
    assert!(
        rig.comp.exists(node.0),
        "a click on the popup is the popup's"
    );

    let catcher = Nid(rig
        .comp
        .named("bingux-popups-catcher DP-1")
        .expect("the catcher"));
    pointer(rig, catcher, "press", 900.0, 500.0, 0x110);
    rig.turn();
    assert!(
        rig.comp.exists(node.0),
        "closing waits for the release, so the click does not fall through to a window"
    );
    pointer(rig, catcher, "release", 900.0, 500.0, 0x110);
    rig.turn();
    assert!(!rig.comp.exists(node.0));
    assert!(rig.comp.named("bingux-popups-catcher DP-1").is_none());
}

#[test]
fn a_popup_that_asks_for_it_closes_on_the_press_outside() {
    // `ShellPopup.qml:177-181`: `onPressed: root.visible = false`.
    let mut popups = with_popup(|| PopupSpec {
        dismiss_on_press: true,
        ..plain_popup()
    });
    let (_, node) = popups.open();
    let rig = &mut popups.rig;
    let catcher = Nid(rig
        .comp
        .named("bingux-popups-catcher DP-1")
        .expect("the catcher"));
    pointer(rig, catcher, "press", 900.0, 500.0, 0x110);
    rig.turn();
    assert!(!rig.comp.exists(node.0), "the press closed it");
}

#[test]
fn the_release_of_the_press_that_opened_a_popup_does_not_close_it() {
    // A right click that asks for a menu is held while the card appears: its release ends over the catcher, and it is no click
    // outside, since its press was not there.
    let mut popups = with_popup(plain_popup);
    let (_, node) = popups.open();
    let rig = &mut popups.rig;
    let catcher = Nid(rig
        .comp
        .named("bingux-popups-catcher DP-1")
        .expect("the catcher"));
    pointer(rig, catcher, "release", 900.0, 500.0, 0x111);
    rig.turn();
    assert!(
        rig.comp.exists(node.0),
        "a release with no press on the catcher is not a click outside"
    );

    pointer(rig, catcher, "press", 900.0, 500.0, 0x111);
    pointer(rig, catcher, "release", 900.0, 500.0, 0x111);
    rig.turn();
    assert!(!rig.comp.exists(node.0), "a press and its release are one");
}

#[test]
fn a_click_on_the_corner_a_card_is_rounded_away_from_is_an_outside_click() {
    // A menu that opens with its corner at the pointer is under the pointer's next click at the same place: the compositor
    // hit-tests the node's rectangle, so the corner the card is cut away from has to count as outside, or the click does nothing.
    let mut popups = with_popup(|| {
        let mut spec = plain_popup();
        spec.look.radius = 20.0;
        spec
    });
    let (_, node) = popups.open();
    let rig = &mut popups.rig;
    pointer(rig, node, "press", 30.0, 30.0, 0x111);
    pointer(rig, node, "release", 30.0, 30.0, 0x111);
    rig.turn();
    assert!(
        rig.comp.exists(node.0),
        "a click where the card is drawn is the card's"
    );

    pointer(rig, node, "press", 1.0, 1.0, 0x111);
    rig.turn();
    assert!(
        rig.comp.exists(node.0),
        "closing waits for the release, as it does for the catcher"
    );
    pointer(rig, node, "release", 1.0, 1.0, 0x111);
    rig.turn();
    assert!(
        !rig.comp.exists(node.0),
        "a click at the corner the rounding cuts away closes the menu"
    );
}

#[test]
fn a_grab_is_held_while_the_popup_is_open_and_released_when_it_closes() {
    let mut popups = with_popup(|| PopupSpec {
        grab: true,
        ..plain_popup()
    });
    assert!(popups.rig.comp.claimed().is_empty());
    let (_, node) = popups.open();
    let rig = &mut popups.rig;
    assert_eq!(
        rig.comp.claimed(),
        ["keyboard"],
        "one keyboard grab, on the popup"
    );
    assert_eq!(
        rig.comp.borrow().claims[0].second,
        i64::try_from(node.0).expect("an id"),
        "for the popup's node"
    );

    rig.comp.key(node.0, "Escape", "", true);
    rig.turn();
    assert!(
        rig.comp.claimed().is_empty(),
        "the grab is released with the popup"
    );
}

#[test]
fn focus_is_not_taken_back_from_a_window_the_user_chose_meanwhile() {
    let mut popups = with_popup(plain_popup);
    let (_, node) = popups.open();
    let rig = &mut popups.rig;
    rig.comp.create_window(51, "Files", "nautilus");
    rig.comp.focus(51);
    rig.turn();

    rig.comp.key(node.0, "Escape", "", true);
    rig.turn();
    assert_eq!(
        rig.stage().focus(),
        Some(Nid(51)),
        "the user's choice stands"
    );
}

#[test]
fn a_popup_that_zooms_scales_about_its_top_edge_with_one_scale_track_on_the_card() {
    let motion = PopupMotion {
        seconds: 0.16,
        curve: Curve::OutCubic,
        slide: 0.0,
        close: None,
    };
    let mut popups = with_popup(move || PopupSpec {
        motion: Some(motion),
        zoom_from: Some(0.9),
        ..plain_popup()
    });
    popups.rig.comp.clear_sent();
    let (_, node) = popups.open();
    let rig = &mut popups.rig;
    let ops = rig.comp.ops();
    let scale_sets = |target: Nid, timed: bool| -> Vec<(Vec<f64>, Option<f64>)> {
        ops.iter()
            .filter_map(|op| match op {
                TxOp::Set {
                    node: n,
                    key,
                    value: MirrorValue::List(v),
                    seconds,
                    ..
                } if n == &target.0 && key == "scale" && seconds.is_some() == timed => {
                    Some((v.clone(), *seconds))
                }
                _ => None,
            })
            .collect()
    };
    assert_eq!(
        scale_sets(node, false),
        [(vec![0.9, 0.9, 1.0], None)],
        "the card starts at 0.9 of its size"
    );
    assert_eq!(
        scale_sets(node, true),
        [(vec![1.0, 1.0, 1.0], Some(0.16))],
        "and grows to full size over the motion's time: one track"
    );
    // Gnoblin scales about the node's pivot: a pivot_y of 0 is the card's top edge (y 32), a pivot_x of 0.5 the middle of it.
    assert_eq!(rig.comp.number(node.0, "pivot_y"), 0.0, "the top edge");
    assert_eq!(rig.comp.number(node.0, "pivot_x"), 0.5, "the middle of it");
    let (_, card_y, _, _) = rect_of(rig, node);
    assert_eq!(card_y, 32.0, "and the card's top edge is there");
    // No second track plays on the zoom's behalf: no lift, no slide.
    assert!(timed_sets(rig, node, "y").is_empty(), "no lift or slide");
    let moved = ops.iter().any(|op| {
        matches!(op, TxOp::Set { node: n, key, value: MirrorValue::Double(v), .. }
            if n == &node.0 && key == "y" && *v != card_y)
    });
    assert!(
        !moved,
        "the card's top edge is never written to anywhere else"
    );
    assert_eq!(
        timed_sets(rig, node, "opacity").len(),
        1,
        "the fade is on the card"
    );
}

#[test]
fn a_popup_grows_from_the_edge_it_hangs_from() {
    let motion = PopupMotion {
        seconds: 0.16,
        curve: Curve::OutCubic,
        slide: 0.0,
        close: None,
    };
    // A card above its anchor (a dock card) rises from its bottom edge; one beside it hangs from the edge that touches it.
    for (side, anchor, pivot) in [
        (Side::Below, Rect::new(100.0, 4.0, 80.0, 24.0), (0.5, 0.0)),
        (Side::Above, Rect::new(100.0, 900.0, 80.0, 24.0), (0.5, 1.0)),
        (Side::Right, Rect::new(100.0, 4.0, 80.0, 24.0), (0.0, 0.0)),
        (Side::Left, Rect::new(400.0, 4.0, 80.0, 24.0), (1.0, 0.0)),
    ] {
        let mut popups = with_popup(move || {
            let mut spec = PopupSpec::new("menu", anchor, (300.0, 200.0));
            spec.gap = 4.0;
            spec.side = side;
            spec.motion = Some(motion);
            spec.zoom_from = Some(0.9);
            spec
        });
        let (_, node) = popups.open();
        let rig = &popups.rig;
        assert_eq!(
            (
                rig.comp.number(node.0, "pivot_x"),
                rig.comp.number(node.0, "pivot_y")
            ),
            pivot,
            "{side:?}"
        );
    }
}

#[test]
fn a_popup_asked_for_again_while_it_fades_out_takes_the_fading_card_over_and_plays_on_from_where_it_is()
 {
    let motion = PopupMotion {
        seconds: 0.16,
        curve: Curve::OutCubic,
        slide: 0.0,
        close: Some((0.12, Curve::OutCubic)),
    };
    let mut popups = with_popup(move || PopupSpec {
        motion: Some(motion),
        zoom_from: Some(0.9),
        ..plain_popup()
    });
    let (id, node) = popups.open();
    let rig = &mut popups.rig;
    rig.shell.handle().close_popup(id);
    rig.turn();
    assert!(rig.comp.exists(node.0), "the card fades out");

    // The same card asked for again, 40 ms into its fade.
    rig.comp.clear_sent();
    rig.advance(Duration::from_millis(40));
    pointer(rig, popups.bar, "press", 5.0, 5.0, 0x110);
    rig.turn();
    let again = popups.opened.borrow().expect("a popup id");
    assert_ne!(again, id, "it is a new popup of the opener's");
    assert_eq!(
        rig.shell.popup_node(again),
        Some(node),
        "on the node that is on screen: no second card beside the fading one"
    );
    let ops = rig.comp.ops();
    let instant = |key: &str| {
        ops.iter().any(|op| {
            matches!(op, TxOp::Set { node: n, key: k, seconds: None, value: MirrorValue::Double(_) | MirrorValue::List(_), .. }
                if n == &node.0 && k == key)
        })
    };
    assert!(
        !instant("opacity") && !instant("scale"),
        "neither the fade nor the scale is written first: the card goes on from what is on screen"
    );
    let fade = timed_sets(rig, node, "opacity");
    assert_eq!(fade.len(), 1, "one fade, to full");
    assert_eq!((fade[0].0, fade[0].1), (1.0, 0.16));
    let grows = ops.iter().any(|op| {
        matches!(op, TxOp::Set { node: n, key, value: MirrorValue::List(v), seconds: Some(s), .. }
            if n == &node.0 && key == "scale" && *v == vec![1.0, 1.0, 1.0] && *s == 0.16)
    });
    assert!(grows, "and one scale track to 1");
    assert_eq!(
        rig.comp.flag(node.0, "input"),
        Some(true),
        "it takes input again"
    );

    // The end of the old fade, cut short by the new write, does not remove the card.
    rig.comp.track_ended(node.0, "opacity", false, None);
    rig.comp.track_ended(node.0, "opacity", true, None);
    rig.advance(Duration::from_millis(600));
    assert!(
        rig.comp.exists(node.0),
        "the card is up, not closed by the end of its old fade"
    );
    assert_eq!(rig.shell.open_popups(), [again]);
    assert_eq!(rig.warnings(), Vec::<String>::new());
}

#[test]
fn a_card_that_is_somewhere_else_or_called_something_else_does_not_take_over_a_fading_one() {
    let motion = PopupMotion {
        seconds: 0.16,
        curve: Curve::OutCubic,
        slide: 0.0,
        close: Some((0.12, Curve::OutCubic)),
    };
    let mut popups = with_popup(move || PopupSpec {
        motion: Some(motion),
        ..plain_popup()
    });
    let (id, node) = popups.open();
    let rig = &mut popups.rig;
    rig.shell.handle().close_popup(id);
    rig.turn();
    let seen = Rc::new(RefCell::new(Seen::default()));
    let mut named = plain_popup();
    named.name = "another".to_owned();
    named.motion = Some(motion);
    let mut moved = plain_popup();
    moved.anchor = Rect::new(700.0, 4.0, 80.0, 24.0);
    moved.motion = Some(motion);
    for spec in [named, moved] {
        let id = rig
            .shell
            .handle()
            .open_popup(spec, Box::new(Probe::new(&seen)));
        rig.turn();
        let other = rig.shell.popup_node(id).expect("its own node");
        assert_ne!(other, node, "a card of its own, the old one goes on fading");
        rig.shell.handle().close_popup(id);
        rig.turn();
    }
    assert!(rig.comp.exists(node.0));
}

#[test]
fn a_card_whose_first_picture_the_compositor_refuses_is_written_again_without_anything_waking_the_shell()
 {
    let motion = PopupMotion {
        seconds: 0.16,
        curve: Curve::OutCubic,
        slide: 0.0,
        close: None,
    };
    let mut popups = with_popup(plain_popup);
    let rig = &mut popups.rig;
    let seen = Rc::new(RefCell::new(Seen::default()));
    let mut spec = plain_popup();
    spec.motion = Some(motion);
    spec.zoom_from = Some(0.9);
    let id = rig
        .shell
        .handle()
        .open_popup(spec, Box::new(Probe::new(&seen)));
    // The compositor refuses every picture of this turn: the rig runs the shell twice at one moment, each time for up to four rounds.
    rig.stage().refuse_pixels = usize::MAX;
    rig.turn();
    let node = rig.shell.popup_node(id).expect("the card's node");
    assert!(
        timed_sets(rig, node, "opacity").is_empty(),
        "the motion waits for the picture it plays on"
    );
    assert_eq!(
        rig.comp.number(node.0, "opacity"),
        0.0,
        "and the card is not shown yet"
    );
    assert!(
        rig.shell.next_wake().is_some(),
        "the shell asks to be woken to write the picture again"
    );
    rig.stage().refuse_pixels = 0;
    rig.advance(Duration::from_millis(200));
    assert_eq!(
        timed_sets(rig, node, "opacity").len(),
        1,
        "the picture went out at the wake and the card's motion began"
    );
    assert_eq!(
        rig.warnings().len(),
        1,
        "one refusal, one warning: {:?}",
        rig.warnings()
    );
}

#[test]
fn a_card_whose_motion_the_compositor_cannot_play_is_shown_whole() {
    let motion = PopupMotion {
        seconds: 0.16,
        curve: Curve::OutCubic,
        slide: 8.0,
        close: None,
    };
    let mut popups = with_popup(move || PopupSpec {
        motion: Some(motion),
        zoom_from: Some(0.9),
        ..plain_popup()
    });
    popups.rig.stage().refuse_timed = true;
    let (_, node) = popups.open();
    let rig = &mut popups.rig;
    assert_eq!(
        rig.comp.number(node.0, "opacity"),
        1.0,
        "a card that was made invisible to wait for its motion is not left so"
    );
    let (_, y, _, _) = rect_of(rig, node);
    assert_eq!(y, 32.0, "it is at its place");
    assert_eq!(
        rig.comp.value(node.0, "scale"),
        Some(MirrorValue::List(vec![1.0, 1.0, 1.0])),
        "at its size"
    );
}

#[test]
fn a_popups_opening_starts_with_its_first_picture_not_when_it_is_made() {
    let motion = PopupMotion {
        seconds: 0.16,
        curve: Curve::OutCubic,
        slide: 8.0,
        close: None,
    };
    let mut popups = with_popup(move || PopupSpec {
        motion: Some(motion),
        zoom_from: Some(0.9),
        ..plain_popup()
    });
    popups.rig.comp.clear_sent();
    let (_, node) = popups.open();
    let ops = popups.rig.comp.ops();
    let first = |wanted: &dyn Fn(&TxOp) -> bool| ops.iter().position(wanted);
    let picture = first(
        &|op| matches!(op, TxOp::Set { node: n, key, .. } if n == &node.0 && key == "pixels"),
    )
    .expect("the popup's first picture");
    let played =
        first(&|op| matches!(op, TxOp::Set { node: n, seconds: Some(_), .. } if n == &node.0))
            .expect("the popup's motion");
    assert!(
        picture < played,
        "the motion is played over a picture that is there: the picture at {picture}, the motion at {played}"
    );
    let invisible = first(&|op| {
        matches!(op, TxOp::Set { node: n, key, value: MirrorValue::Double(v), seconds: None, .. }
            if n == &node.0 && key == "opacity" && *v == 0.0)
    })
    .expect("it starts invisible");
    assert!(invisible < picture, "and stays so until then");
}

#[test]
fn a_popup_closed_before_its_first_picture_never_plays_its_opening() {
    let motion = PopupMotion {
        seconds: 0.16,
        curve: Curve::OutCubic,
        slide: 8.0,
        close: None,
    };
    let mut popups = with_popup(plain_popup);
    let rig = &mut popups.rig;
    let seen = Rc::new(RefCell::new(Seen::default()));
    let mut spec = plain_popup();
    spec.motion = Some(motion);
    spec.zoom_from = Some(0.9);
    rig.comp.clear_sent();
    // Opened and closed in one turn: the popup is closed before the turn paints it.
    let id = rig
        .shell
        .handle()
        .open_popup(spec, Box::new(Probe::new(&seen)));
    rig.shell.handle().close_popup(id);
    rig.turn();
    let node = rig.shell.popup_node(id).expect("it is fading out");
    assert_eq!(
        timed_sets(rig, node, "opacity").len(),
        1,
        "only the fade out"
    );
    assert!(timed_sets(rig, node, "y").is_empty(), "no slide into place");
    let zoomed = rig.comp.ops().into_iter().any(|op| {
        matches!(op, TxOp::Set { node: n, key, seconds: Some(_), .. } if n == node.0 && key == "scale")
    });
    assert!(!zoomed, "and no zoom");
}

#[test]
fn a_popup_with_motion_fades_in_and_out_and_is_removed_when_the_compositor_says_it_ended() {
    let motion = PopupMotion {
        seconds: 0.18,
        curve: Curve::OutCubic,
        slide: 8.0,
        close: None,
    };
    let mut popups = with_popup(move || PopupSpec {
        motion: Some(motion),
        ..plain_popup()
    });
    popups.rig.comp.clear_sent();
    let (id, node) = popups.open();
    let rig = &mut popups.rig;

    let instant_zero = rig.comp.ops().into_iter().any(|op| {
        matches!(op, TxOp::Set { node: n, key, value: MirrorValue::Double(v), seconds: None, .. } if n == node.0 && key == "opacity" && v == 0.0)
    });
    assert!(
        instant_zero,
        "it starts invisible: an instant write of 0 precedes the timed one"
    );
    let fade = timed_sets(rig, node, "opacity");
    assert_eq!(fade.len(), 1);
    assert_eq!((fade[0].0, fade[0].1), (1.0, 0.18));
    let slide = timed_sets(rig, node, "y");
    assert_eq!(slide.len(), 1, "and slides into place");
    assert_eq!(slide[0].0, 32.0, "to the card's place");

    rig.comp.clear_sent();
    rig.shell.handle().close_popup(id);
    rig.turn();
    assert!(
        rig.comp.exists(node.0),
        "it is still there while it fades out"
    );
    let out = timed_sets(rig, node, "opacity");
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].0, 0.0);
    assert_eq!(
        rig.comp.flag(node.0, "input"),
        Some(false),
        "a closing popup takes no input"
    );
    assert_eq!(
        rig.stage().focus(),
        Some(Nid(popups.window)),
        "the keyboard is back as soon as it starts to close"
    );

    rig.comp.track_ended(node.0, "opacity", true, None);
    rig.turn();
    assert!(!rig.comp.exists(node.0));
    assert!(rig.comp.named("bingux-popups DP-1").is_none());
}

#[test]
fn while_a_dismissed_popup_fades_out_its_catcher_lets_clicks_through_until_another_opens() {
    let motion = PopupMotion {
        seconds: 0.18,
        curve: Curve::OutCubic,
        slide: 8.0,
        close: None,
    };
    let mut popups = with_popup(move || PopupSpec {
        motion: Some(motion),
        ..plain_popup()
    });
    let (_, first) = popups.open();
    let catcher = Nid(popups
        .rig
        .comp
        .named("bingux-popups-catcher DP-1")
        .expect("the catcher"));
    assert_ne!(
        popups.rig.comp.flag(catcher.0, "input"),
        Some(false),
        "the catcher of an open card takes clicks"
    );

    pointer(&popups.rig, catcher, "press", 900.0, 500.0, 0x110);
    pointer(&popups.rig, catcher, "release", 900.0, 500.0, 0x110);
    popups.rig.turn();
    assert!(popups.rig.comp.exists(first.0), "the card fades out");
    assert_eq!(
        popups.rig.comp.flag(catcher.0, "input"),
        Some(false),
        "while it fades, the next click goes through to what is under the layer"
    );
    // The pick skips a node with `input` off and goes on to what is under it: the layer's own group, which covers the output,
    // must take no pointer either, or it would take the click the catcher lets through.
    let group = popups
        .rig
        .comp
        .named("bingux-popups DP-1")
        .expect("the layer's group");
    assert_eq!(
        popups.rig.comp.flag(group, "input"),
        Some(false),
        "the layer's group takes no pointer"
    );

    // That click opens another card before the first has gone: the layer is the same, and its catcher takes clicks again.
    let seen = Rc::new(RefCell::new(Seen::default()));
    let mut other = plain_popup();
    other.name = "other menu".to_owned();
    other.motion = Some(motion);
    let second_id = popups
        .rig
        .shell
        .handle()
        .open_popup(other, Box::new(Probe::new(&seen)));
    popups.rig.turn();
    let second = popups
        .rig
        .shell
        .popup_node(second_id)
        .expect("the second card's node");
    assert_ne!(second, first);
    assert!(
        popups.rig.comp.exists(first.0),
        "the first card still fades"
    );
    assert_eq!(
        popups.rig.comp.named("bingux-popups-catcher DP-1"),
        Some(catcher.0),
        "one layer"
    );
    assert_eq!(popups.rig.comp.flag(catcher.0, "input"), Some(true));

    popups.rig.comp.track_ended(first.0, "opacity", true, None);
    popups.rig.turn();
    assert!(!popups.rig.comp.exists(first.0));
    assert_eq!(
        popups.rig.comp.flag(catcher.0, "input"),
        Some(true),
        "the end of the first card's fade leaves the open one's catcher as it is"
    );
    assert_eq!(popups.rig.warnings(), Vec::<String>::new());
}

#[test]
fn a_popup_that_opens_whole_and_has_no_fade_out_closes_at_once() {
    // A switcher under reduced motion: no time to open, none to leave. The compositor takes no zero-second animation, so the
    // popup is removed in the turn that closes it and no fade is asked for.
    let motion = PopupMotion {
        seconds: 0.0,
        curve: Curve::OutCubic,
        slide: 0.0,
        close: Some((0.0, Curve::OutCubic)),
    };
    let mut popups = with_popup(move || PopupSpec {
        motion: Some(motion),
        ..plain_popup()
    });
    let (id, node) = popups.open();
    let rig = &mut popups.rig;
    rig.comp.clear_sent();
    rig.shell.handle().close_popup(id);
    rig.turn();
    assert!(
        timed_sets(rig, node, "opacity").is_empty(),
        "no fade is asked for"
    );
    assert!(!rig.comp.exists(node.0), "it is gone in the same turn");
}

#[test]
fn the_layer_of_the_last_popup_is_destroyed_whole_so_that_no_late_report_can_name_the_next_layers_node()
 {
    // The compositor gives the ids of destroyed nodes to the nodes made next, and it reports a child that left with its parent
    // only later. A catcher destroyed only with its group would be reported gone after the next popup's layer had taken its
    // id, and the host would close that layer's popups: a history opened again just after it closed never heard Escape. So the
    // host destroys the catcher itself, which makes the stage forget it, and then the group.
    let motion = PopupMotion {
        seconds: 0.0,
        curve: Curve::OutCubic,
        slide: 0.0,
        close: Some((0.0, Curve::OutCubic)),
    };
    let mut popups = with_popup(move || PopupSpec {
        motion: Some(motion),
        ..plain_popup()
    });
    let (id, _) = popups.open();
    let rig = &mut popups.rig;
    let catcher = rig.node("bingux-popups-catcher DP-1");
    let group = rig.node("bingux-popups DP-1");
    rig.comp.clear_sent();
    rig.shell.handle().close_popup(id);
    rig.turn();
    let destroyed: Vec<u64> = rig
        .comp
        .ops()
        .into_iter()
        .filter_map(|op| match op {
            TxOp::Destroy { node } => Some(node),
            _ => None,
        })
        .collect();
    let at = |node: Nid| destroyed.iter().position(|destroyed| *destroyed == node.0);
    assert!(
        at(catcher).is_some() && at(group).is_some(),
        "both the catcher and the group were destroyed by the host: {destroyed:?}"
    );
    assert!(at(catcher) < at(group), "the catcher first");
}

#[test]
fn a_closing_popup_is_removed_at_its_deadline_if_the_compositor_never_says_it_ended() {
    let motion = PopupMotion {
        seconds: 0.1,
        curve: Curve::Linear,
        slide: 0.0,
        close: None,
    };
    let mut popups = with_popup(move || PopupSpec {
        motion: Some(motion),
        ..plain_popup()
    });
    let (id, node) = popups.open();
    let rig = &mut popups.rig;
    rig.shell.handle().close_popup(id);
    rig.turn();
    assert!(
        rig.shell.next_wake().is_some(),
        "the shell asks to be woken at the deadline"
    );
    rig.advance(Duration::from_millis(400));
    assert!(!rig.comp.exists(node.0));
}

#[test]
fn a_cancelled_open_does_not_remove_a_popup_that_is_closing() {
    let motion = PopupMotion {
        seconds: 0.2,
        curve: Curve::Linear,
        slide: 0.0,
        close: None,
    };
    let mut popups = with_popup(move || PopupSpec {
        motion: Some(motion),
        ..plain_popup()
    });
    let (id, node) = popups.open();
    let rig = &mut popups.rig;
    rig.shell.handle().close_popup(id);
    rig.turn();
    // The open animation's track is cut short by the close's: that is not the close having ended.
    rig.comp.track_ended(node.0, "opacity", false, None);
    rig.turn();
    assert!(rig.comp.exists(node.0), "only a completed fade removes it");
    rig.comp.track_ended(node.0, "opacity", true, None);
    rig.turn();
    assert!(!rig.comp.exists(node.0));
}

#[test]
fn closing_a_popup_closes_the_popups_opened_from_it() {
    let mut popups = with_popup(plain_popup);
    let (parent, parent_node) = popups.open();
    let rig = &mut popups.rig;
    let mut child = PopupSpec::new(
        "submenu",
        Rect::new(110.0, 40.0, 200.0, 24.0),
        (150.0, 100.0),
    );
    child.parent = Some(parent);
    child.side = Side::Right;
    child.align = Align::Start;
    let seen = Rc::new(RefCell::new(Seen::default()));
    let child_id = rig
        .shell
        .handle()
        .open_popup(child, Box::new(Probe::new(&seen)));
    rig.turn();
    let child_node = rig.shell.popup_node(child_id).expect("the child");
    assert_eq!(
        rig.stage().focus(),
        Some(child_node),
        "the topmost popup has the keyboard"
    );
    assert_eq!(rig.shell.open_popups(), [parent, child_id]);

    rig.comp.key(child_node.0, "Escape", "", true);
    rig.turn();
    assert!(!rig.comp.exists(child_node.0), "Escape closes the topmost");
    assert!(rig.comp.exists(parent_node.0));
    assert_eq!(
        rig.stage().focus(),
        Some(parent_node),
        "and the keyboard goes to the one below"
    );

    rig.shell.handle().close_popup(parent);
    rig.turn();
    assert!(!rig.comp.exists(parent_node.0));
    assert_eq!(rig.stage().focus(), Some(Nid(popups.window)));
}

#[test]
fn a_request_queued_outside_a_turn_asks_for_one_turn() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let seen = Rc::new(RefCell::new(Seen::default()));
    let asked = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&asked);
    rig.shell.set_notify(Arc::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    }));
    rig.start();
    rig.turn();
    let handle = rig.shell.handle();
    // A timer callback opens a popup and resizes it: the plugin thread is asked once, and the popup appears on that turn.
    let id = handle.open_popup(
        PopupSpec::new("menu", Rect::new(10.0, 10.0, 50.0, 20.0), (100.0, 100.0)),
        Box::new(Probe::new(&seen)),
    );
    handle.resize_popup(id, (120.0, 100.0));
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    rig.turn();
    assert!(rig.shell.popup_node(id).is_some(), "the popup opened");
    handle.close_popup(id);
    assert_eq!(
        asked.load(Ordering::SeqCst),
        2,
        "and a later request asks again"
    );
}

#[test]
fn a_popup_content_is_told_where_its_node_is_once_before_its_first_paint() {
    let mut rig = two_outputs();
    let seen = Rc::new(RefCell::new(Seen::default()));
    let id = rig.shell.handle().open_popup(
        PopupSpec::new("menu", Rect::new(40.0, 30.0, 50.0, 20.0), (100.0, 100.0)),
        Box::new(Probe::new(&seen)),
    );
    rig.start();
    rig.turn();
    let node = rig.shell.popup_node(id).expect("the popup's node");
    {
        let seen = seen.borrow();
        assert_eq!(seen.attached.len(), 1, "told once: {:?}", seen.attached);
        let (told, connector, origin, paints) = &seen.attached[0];
        assert_eq!(*told, node, "the popup's own buffer node");
        assert_eq!(connector, "DP-1");
        let (x, y, _, _) = card_of(&rig, node);
        assert_eq!(*origin, (x, y), "where its node's top left is");
        assert_eq!(*paints, 0, "before the first paint");
        assert!(seen.renders > 0, "and then it painted");
    }
    rig.advance(Duration::from_millis(100));
    assert_eq!(seen.borrow().attached.len(), 1, "never told again");
    assert_eq!(rig.warnings(), Vec::<String>::new());
}

#[test]
fn a_popup_whose_output_goes_away_is_removed() {
    let mut rig = two_outputs();
    let seen = Rc::new(RefCell::new(Seen::default()));
    let id = rig.shell.handle().open_popup(
        PopupSpec::new("menu", Rect::new(2000.0, 10.0, 50.0, 20.0), (100.0, 100.0)),
        Box::new(Probe::new(&seen)),
    );
    rig.start();
    rig.turn();
    let node = rig
        .shell
        .popup_node(id)
        .expect("a popup on the second output");
    assert!(
        rig.comp.named("bingux-popups HDMI-A-1").is_some(),
        "it opened on the output its anchor is on"
    );
    rig.comp.destroy(HDMI);
    rig.turn();
    rig.advance(Duration::from_millis(31));
    assert!(!rig.comp.exists(node.0));
    assert!(rig.shell.open_popups().is_empty());
}

// ---- the frame loop ---------------------------------------------------------------------------------------------------

#[test]
fn an_idle_shell_writes_nothing_and_asks_for_no_wake() {
    let mut popups = with_popup(plain_popup);
    let (_, node) = popups.open();
    let rig = &mut popups.rig;
    rig.turn();
    rig.comp.clear_sent();
    for _ in 0..120 {
        rig.advance(FRAME);
    }
    assert_eq!(
        rig.stage().any_picture_writes(),
        0,
        "two seconds of nothing: no picture was written"
    );
    assert!(
        rig.comp.transactions().is_empty(),
        "and nothing at all was sent: {:?}",
        rig.comp.transactions()
    );
    assert_eq!(
        rig.shell.next_wake(),
        None,
        "the shell sleeps until something happens"
    );
    assert!(rig.comp.exists(node.0));
}

#[test]
fn input_paints_only_what_the_content_says_changed() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let seen = Rc::new(RefCell::new(Seen::default()));
    rig.shell.add_surface(bar_spec(), probe_factory(&seen));
    rig.start();
    let node = rig.node("bar DP-1");
    let before = rig.stage().picture_writes(node);

    pointer(&rig, node, "motion", 7.0, 7.0, 0);
    rig.turn();
    assert_eq!(rig.stage().picture_writes(node), before + 1);
    let written = picture(&mut rig, node);
    assert_eq!(
        written.damage,
        [[0, 0, 2, 2]],
        "the content's rectangle, and the compositor repaints only that"
    );

    // An input the content ignores (it reports no damage) writes nothing.
    seen.borrow_mut().damage = None;
    let writes = rig.stage().picture_writes(node);
    rig.shell.handle().repaint(node);
    rig.turn();
    assert_eq!(
        rig.stage().picture_writes(node),
        writes,
        "a paint that changed nothing is not sent"
    );

    // Damage over the whole picture is the empty list, which says the same without a rectangle.
    seen.borrow_mut().damage = Some(vec![[0, 0, 1920, 32]]);
    rig.shell.handle().repaint(node);
    rig.turn();
    assert!(picture(&mut rig, node).damage.is_empty());
    // More than 64 rectangles are the one that holds them.
    seen.borrow_mut().damage = Some((0..70).map(|i| [i * 4, 0, 2, 2]).collect());
    rig.shell.handle().repaint(node);
    rig.turn();
    assert_eq!(picture(&mut rig, node).damage, [[0, 0, 278, 2]]);
}

#[test]
fn two_pictures_written_before_the_compositor_answers_both_go_each_naming_what_it_changed() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let seen = Rc::new(RefCell::new(Seen::default()));
    rig.shell.add_surface(bar_spec(), probe_factory(&seen));
    rig.start();
    rig.turn();
    let node = rig.node("bar DP-1");
    let before = rig.stage().picture_writes(node);

    // Two turns before the compositor takes a transaction. A picture's rows are whole but its damage names only what changed since
    // the picture before it, so the tree client keeps every picture and the compositor repaints the damage of each: the shell
    // does not repeat the first picture's damage in the second.
    seen.borrow_mut().damage = Some(vec![[0, 0, 64, 8]]);
    rig.shell.handle().repaint(node);
    rig.shell.pump(rig.now);
    seen.borrow_mut().damage = Some(vec![[128, 16, 64, 8]]);
    rig.shell.handle().repaint(node);
    rig.shell.pump(rig.now);
    rig.stage().sync();
    assert_eq!(
        rig.stage().picture_writes(node),
        before + 2,
        "the two pictures went as two writes"
    );
    assert_eq!(
        rig.stage().picture_damage(node)[before..],
        [vec![[0, 0, 64, 8]], vec![[128, 16, 64, 8]]],
        "each picture names what it changed, in the order they were written"
    );

    rig.turn();
    seen.borrow_mut().damage = Some(vec![[300, 0, 10, 10]]);
    rig.shell.handle().repaint(node);
    rig.turn();
    assert_eq!(picture(&mut rig, node).damage, [[300, 0, 10, 10]]);
    assert!(rig.warnings().is_empty(), "{:?}", rig.warnings());
}

#[test]
fn a_content_with_an_animation_is_painted_at_its_due_times_and_not_between() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let seen = Rc::new(RefCell::new(Seen::default()));
    rig.shell.add_surface(bar_spec(), probe_factory(&seen));
    rig.start();
    let node = rig.node("bar DP-1");
    let start = rig.now;
    seen.borrow_mut().due = Some(start + FRAME);
    assert_eq!(
        rig.shell.next_wake(),
        Some(start + FRAME),
        "the shell asks to be woken for the next frame"
    );
    let base = rig.stage().picture_writes(node);

    rig.advance(Duration::from_millis(5));
    assert_eq!(rig.stage().picture_writes(node), base, "not due yet");
    rig.advance(Duration::from_millis(11));
    assert_eq!(rig.stage().picture_writes(node), base + 1, "due: one frame");
    let ticks = seen.borrow().ticks;
    seen.borrow_mut().due = None;
    rig.advance(Duration::from_millis(100));
    assert_eq!(
        rig.stage().picture_writes(node),
        base + 1,
        "the animation ended and the writes stopped"
    );
    assert_eq!(
        seen.borrow().ticks,
        ticks,
        "and the content is not ticked either"
    );
}

#[test]
fn a_content_woken_from_another_thread_is_ticked_without_any_input() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let seen = Rc::new(RefCell::new(Seen::default()));
    rig.shell.add_surface(bar_spec(), probe_factory(&seen));
    let woken = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&woken);
    rig.shell.set_notify(Arc::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    }));
    rig.start();
    let waker = rig.shell.waker();
    let ticks = seen.borrow().ticks;

    std::thread::spawn(move || {
        waker.wake();
        waker.wake();
    })
    .join()
    .expect("the thread ends");
    assert_eq!(
        woken.load(Ordering::SeqCst),
        1,
        "the plugin thread is asked once, however many times the wake came"
    );
    rig.turn();
    assert_eq!(
        seen.borrow().ticks,
        ticks + 1,
        "the next turn gave the content its frame"
    );
}

#[test]
fn a_panic_in_a_contents_turn_leaves_the_shell_able_to_ask_for_the_next_turn() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let seen = Rc::new(RefCell::new(Seen::default()));
    rig.shell.add_surface(bar_spec(), probe_factory(&seen));
    let asked = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&asked);
    rig.shell.set_notify(Arc::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    }));
    rig.start();
    rig.turn();
    let bar = rig.node("bar DP-1");
    let handle = rig.shell.handle();

    // A callback of a plugin asks for a repaint; the turn that serves it panics in the content, as a plugin's callback may.
    seen.borrow_mut().panic_in_tick = true;
    handle.repaint(bar);
    assert_eq!(
        asked.load(Ordering::SeqCst),
        1,
        "the first ask reached the plugin thread"
    );
    let now = rig.now;
    let turn = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| rig.shell.pump(now)));
    assert!(
        turn.is_err(),
        "the panic left the turn (the compositor's callback guard catches it)"
    );

    handle.repaint(bar);
    assert_eq!(
        asked.load(Ordering::SeqCst),
        2,
        "a request queued after the panic asks for a turn again: the turn that panicked cleared the flag of the ask"
    );
    rig.turn();
    assert!(seen.borrow().renders > 0, "and the next turn runs");
}

#[test]
fn a_thread_started_before_the_shell_wakes_it_and_the_handler_runs_on_the_next_turn() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let seen = Rc::new(RefCell::new(Seen::default()));
    rig.shell.add_surface(bar_spec(), probe_factory(&seen));
    let late = bingux_shell_host::LateWaker::new();
    // Before it is bound a wake is not an error, and asks for nothing.
    late.wake();
    let woken = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&woken);
    rig.shell.set_notify(Arc::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    }));
    let ran = Rc::new(RefCell::new(0usize));
    let count = Rc::clone(&ran);
    rig.shell.on_wake(move || *count.borrow_mut() += 1);
    rig.shell.bind(&late);
    rig.start();
    rig.turn();
    assert_eq!(
        *ran.borrow(),
        0,
        "a turn nobody asked for does not run the handler"
    );

    let from_worker = late.clone();
    std::thread::spawn(move || {
        from_worker.wake();
        from_worker.wake();
    })
    .join()
    .expect("the thread ends");
    assert_eq!(
        woken.load(Ordering::SeqCst),
        1,
        "the plugin thread is asked once"
    );
    rig.turn();
    assert_eq!(*ran.borrow(), 1, "the handler ran once on that turn");
    rig.turn();
    assert_eq!(*ran.borrow(), 1, "and not again on the next");
}

#[test]
fn an_output_with_no_size_gets_no_node_and_no_warning() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 0.0, 0.0), 1.0)]);
    let seen = Rc::new(RefCell::new(Seen::default()));
    rig.shell.add_surface(bar_spec(), probe_factory(&seen));
    rig.start();
    assert!(rig.comp.named("bar DP-1").is_none());
    assert!(
        rig.logs
            .borrow()
            .iter()
            .all(|(level, _)| *level != Level::Warn)
    );
}

// ---- the cost of a turn ------------------------------------------------------------------------------------------------

#[test]
fn an_idle_turn_is_never_logged() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let seen = Rc::new(RefCell::new(Seen::default()));
    rig.shell.add_surface(bar_spec(), probe_factory(&seen));
    rig.start();
    let before = rig.logs.borrow().len();
    for _ in 0..5 {
        rig.turn();
    }
    assert_eq!(
        rig.logs.borrow().len(),
        before,
        "nothing is logged by turns that did nothing"
    );
}

// ---- popups made by a toolkit's popup backend ---------------------------------------------------------------------------

/// A popup whose opener places it, builds it in the host's turn, hears about it and keeps the keyboard.
struct Backed {
    rig: Rig,
    bar: Nid,
    bar_seen: Rc<RefCell<Seen>>,
    popup_seen: Rc<RefCell<Seen>>,
    events: Rc<RefCell<Vec<&'static str>>>,
    handle: Handle,
    opened: Rc<RefCell<Option<bingux_shell_host::PopupId>>>,
}

fn backed() -> Backed {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let bar_seen = Rc::new(RefCell::new(Seen::default()));
    let popup_seen = Rc::new(RefCell::new(Seen::default()));
    let events = Rc::new(RefCell::new(Vec::new()));
    let opened = Rc::new(RefCell::new(None));
    let handle_slot: Rc<RefCell<Option<Handle>>> = Rc::default();
    let (bar_for_factory, popup_for_factory, events_for_factory) = (
        Rc::clone(&bar_seen),
        Rc::clone(&popup_seen),
        Rc::clone(&events),
    );
    let (opened_slot, handle_for_factory) = (Rc::clone(&opened), Rc::clone(&handle_slot));
    rig.shell.add_surface(
        bar_spec(),
        Box::new(move |attach: &Attach| {
            let mut probe = Probe::new(&bar_for_factory);
            let handle: Handle = attach.handle.clone();
            *handle_for_factory.borrow_mut() = Some(handle.clone());
            let (node, popup_seen, events, opened) = (
                attach.node,
                Rc::clone(&popup_for_factory),
                Rc::clone(&events_for_factory),
                Rc::clone(&opened_slot),
            );
            probe.on_input = Some(Box::new(move |input| {
                if !matches!(input, Input::PointerButton { pressed: true, .. }) {
                    return;
                }
                let (popup_seen, events) = (Rc::clone(&popup_seen), Rc::clone(&events));
                let id = handle.open_popup_with(move || {
                    events.borrow_mut().push("built");
                    let mut spec = PopupSpec::new("menu", Rect::default(), (200.0, 150.0));
                    spec.rect = Some(Rect::new(500.0, 100.0, 200.0, 150.0));
                    spec.close_on_escape = false;
                    spec.key_target = Some(node);
                    let (on_open, on_dismiss) = (Rc::clone(&events), Rc::clone(&events));
                    spec.hooks = bingux_shell_host::Hooks {
                        on_open: Some(Rc::new(move || on_open.borrow_mut().push("open"))),
                        on_dismiss: Some(Rc::new(move || on_dismiss.borrow_mut().push("dismiss"))),
                        ..bingux_shell_host::Hooks::default()
                    };
                    Some((spec, Box::new(Probe::new(&popup_seen)) as Box<dyn Content>))
                });
                *opened.borrow_mut() = Some(id);
            }));
            Box::new(probe)
        }),
    );
    rig.start();
    rig.turn();
    let bar = rig.node("bar DP-1");
    let handle = handle_slot.borrow().clone().expect("the factory ran");
    Backed {
        rig,
        bar,
        bar_seen,
        popup_seen,
        events,
        handle,
        opened,
    }
}

impl Backed {
    fn open(&mut self) -> Nid {
        pointer(&self.rig, self.bar, "press", 5.0, 5.0, 0x110);
        self.rig.turn();
        let id = self.opened.borrow().expect("a popup id");
        self.rig.shell.popup_node(id).expect("the popup's node")
    }
}

#[test]
fn a_popup_made_by_its_opener_is_built_in_the_hosts_turn_and_goes_where_the_opener_put_it() {
    let mut backed = backed();
    assert!(backed.events.borrow().is_empty());
    let node = backed.open();
    assert_eq!(*backed.events.borrow(), ["built", "open"]);
    assert_eq!(
        card_of(&backed.rig, node),
        (500.0, 100.0, 200.0, 150.0),
        "exactly the rectangle the opener gave, in the layer's coordinates"
    );
    assert_eq!(backed.rig.warnings(), Vec::<String>::new());
}

#[test]
fn the_keys_a_popup_hears_go_to_the_content_that_opened_it() {
    let mut backed = backed();
    let node = backed.open();
    assert_eq!(
        backed.rig.stage().focus(),
        Some(node),
        "the popup holds the seat's keyboard"
    );
    backed.rig.comp.key(node.0, "a", "a", true);
    backed.rig.comp.key(node.0, "a", "a", false);
    backed.rig.turn();
    let heard = |seen: &Rc<RefCell<Seen>>| {
        seen.borrow()
            .inputs
            .iter()
            .filter(|input| matches!(input, Input::Key { key, .. } if key == "a"))
            .count()
    };
    assert_eq!(heard(&backed.bar_seen), 2, "the opener heard both events");
    assert_eq!(heard(&backed.popup_seen), 0, "the popup heard neither");

    backed.rig.comp.key(node.0, "Escape", "", true);
    backed.rig.turn();
    assert!(
        backed.rig.comp.exists(node.0),
        "the opener closes the popup, not the host, when it says so"
    );
}

#[test]
fn an_outside_click_tells_the_opener_before_the_popup_is_closed() {
    let mut backed = backed();
    let node = backed.open();
    let catcher = Nid(backed
        .rig
        .comp
        .named("bingux-popups-catcher DP-1")
        .expect("the catcher"));
    pointer(&backed.rig, catcher, "press", 900.0, 500.0, 0x110);
    pointer(&backed.rig, catcher, "release", 900.0, 500.0, 0x110);
    backed.rig.turn();
    assert_eq!(*backed.events.borrow(), ["built", "open", "dismiss"]);
    assert!(!backed.rig.comp.exists(node.0));
}

#[test]
fn a_popup_can_be_given_a_new_size_while_it_is_open() {
    let mut backed = backed();
    let node = backed.open();
    let id = backed.opened.borrow().expect("a popup id");
    backed.handle.resize_popup(id, (260.0, 180.0));
    backed.rig.turn();
    assert_eq!(
        card_of(&backed.rig, node),
        (500.0, 100.0, 260.0, 180.0),
        "the card follows"
    );
    let (x, y, width, _) = rect_of(&backed.rig, node);
    assert_eq!(
        (x, y, width),
        (500.0, 100.0, 260.0),
        "and stays where it was"
    );
    let seen = backed.popup_seen.borrow();
    let last = seen.resizes.last().expect("the content was told");
    assert_eq!((last.0, last.1), (260.0, 180.0));
    drop(seen);
    let written = picture(&mut backed.rig, node);
    assert_eq!((written.width, written.height), (260, 180));
}

#[test]
fn a_popup_gets_its_size_and_place_in_the_transaction_of_the_picture_drawn_for_them() {
    let mut popups = with_popup(plain_popup);
    let (id, node) = popups.open();
    let rig = &mut popups.rig;
    let handle = rig.shell.handle();
    handle.resize_popup(id, (260.0, 180.0));
    handle.set_popup_number(id, "y", 50.0);
    rig.comp.clear_sent();
    rig.turn();
    let written = picture(rig, node);
    assert_eq!((written.width, written.height), (260, 180));
    assert_eq!(
        rect_of(rig, node),
        (rig.comp.number(node.0, "x"), 50.0, 260.0, 180.0),
        "the size and the place are the picture's"
    );
    let ops = rig.comp.ops();
    let at = |key: &str| {
        ops.iter().position(
            |op| matches!(op, TxOp::Set { node: n, key: k, .. } if n == &node.0 && k == key),
        )
    };
    assert!(
        at("width").is_some() && at("pixels").is_some(),
        "the size and the picture are both written: {ops:?}"
    );
}

#[test]
fn a_popup_keeps_the_size_its_picture_was_drawn_for_while_its_new_picture_waits_for_a_turn() {
    let mut popups = with_popup(plain_popup);
    // A card whose picture is as big as a turn writes: the card behind it is left owed its picture for a turn.
    let mut big = PopupSpec::new("big", Rect::new(0.0, 100.0, 10.0, 10.0), (1800.0, 1300.0));
    big.rect = Some(Rect::new(0.0, 100.0, 1800.0, 1300.0));
    big.free = true;
    big.keyboard = false;
    big.close_on_escape = false;
    let seen = Rc::clone(&popups.seen);
    let big_id = popups
        .rig
        .shell
        .handle()
        .open_popup(big, Box::new(Probe::new(&seen)));
    popups.rig.turn();
    let (id, node) = popups.open();
    let rig = &mut popups.rig;
    let before = rect_of(rig, node);
    let handle = rig.shell.handle();
    handle.resize_popup(big_id, (1801.0, 1300.0));
    handle.resize_popup(id, (260.0, 180.0));
    handle.set_popup_number(id, "y", before.1 + 40.0);
    rig.shell.stage().sync();
    rig.shell.pump(rig.now);
    rig.shell.stage().sync();
    let owed = picture(rig, node);
    assert_eq!(
        (owed.width, owed.height, rect_of(rig, node)),
        (300, 200, before),
        "the turn went to the big picture: the card has its old picture and its old size and place"
    );
    // The new picture comes within a few turns (a turn that has used its slice leaves a card to the next), and at no turn on the way
    // is the card half changed: it has the old picture with the old size and place, or the new with the new.
    let after = (260, 180, (before.0, before.1 + 40.0, 260.0, 180.0));
    let mut seen_states = Vec::new();
    for _ in 0..6 {
        rig.shell.stage().sync();
        rig.shell.pump(rig.now);
        rig.shell.stage().sync();
        let written = picture(rig, node);
        let state = (written.width, written.height, rect_of(rig, node));
        seen_states.push(state);
        if state == after {
            break;
        }
    }
    assert_eq!(
        seen_states.last(),
        Some(&after),
        "the new picture, size and place arrive together"
    );
    assert!(
        seen_states
            .iter()
            .all(|state| *state == after || *state == (300, 200, before)),
        "no turn shows the new picture with the old size or place, or the reverse: {seen_states:?}"
    );
}

#[test]
fn a_popup_given_the_size_it_has_is_not_drawn_again() {
    let mut popups = with_popup(plain_popup);
    let (id, node) = popups.open();
    let rig = &mut popups.rig;
    let handle = rig.shell.handle();
    handle.resize_popup(id, (300.0, 200.0));
    rig.comp.clear_sent();
    rig.turn();
    let ops = rig.comp.ops();
    assert!(
        !ops.iter()
            .any(|op| matches!(op, TxOp::Set { node: n, .. } if n == &node.0)),
        "nothing is written for a card whose size did not change: {ops:?}"
    );
}

/// A content that asks for another size of its card from its tick, as a card that grows to follow its rows does.
struct Asker {
    handle: Handle,
    id: Rc<std::cell::Cell<Option<bingux_shell_host::PopupId>>>,
    asked: bool,
}

impl Content for Asker {
    fn resize(&mut self, _: f64, _: f64, _: f64, _: &Caps) {}
    fn input(&mut self, _: &Input) {}
    fn tick(&mut self, _: Instant) {
        if let (false, Some(id)) = (self.asked, self.id.get()) {
            self.asked = true;
            self.handle.resize_popup(id, (260.0, 180.0));
        }
    }
    fn next_frame_due(&self) -> Option<Instant> {
        None
    }
    fn render(&mut self, frame: &mut Frame) -> Damage {
        for pixel in frame.rows_mut().as_chunks_mut::<4>().0 {
            *pixel = [40, 40, 40, 255];
        }
        Damage::full(frame)
    }
}

#[test]
fn a_size_a_content_asks_for_in_its_tick_is_drawn_and_written_in_the_same_turn() {
    let mut popups = with_popup(plain_popup);
    let rig = &mut popups.rig;
    let handle = rig.shell.handle();
    let id = Rc::new(std::cell::Cell::new(None));
    let asker = Asker {
        handle: handle.clone(),
        id: Rc::clone(&id),
        asked: false,
    };
    let mut spec = plain_popup();
    spec.rect = Some(Rect::new(500.0, 100.0, 300.0, 200.0));
    spec.keyboard = false;
    let opened = handle.open_popup(spec, Box::new(asker));
    id.set(Some(opened));
    // Opened, drawn at its first size, and asked for another in that first tick: all in one turn.
    rig.shell.stage().sync();
    rig.shell.pump(rig.now);
    rig.shell.stage().sync();
    let node = rig.shell.popup_node(opened).expect("the popup's node");
    let written = picture(rig, node);
    assert_eq!(
        (
            written.width,
            written.height,
            rect_of(rig, node).2,
            rect_of(rig, node).3
        ),
        (260, 180, 260.0, 180.0),
        "the picture and the size are the ones the tick asked for, after one turn"
    );
}

fn free_card() -> PopupSpec {
    let mut spec = PopupSpec::new(
        "card",
        Rect::new(1500.0, 40.0, 384.0, 100.0),
        (384.0, 100.0),
    );
    spec.rect = Some(Rect::new(1500.0, 40.0, 384.0, 100.0));
    spec.free = true;
    spec.keyboard = false;
    spec.close_on_escape = false;
    spec
}

#[test]
fn a_free_card_has_no_catcher_takes_no_keyboard_and_survives_close_all() {
    let mut popups = with_popup(free_card);
    let (id, _) = popups.open();
    let rig = &mut popups.rig;
    assert!(
        rig.comp.named("bingux-popups-catcher DP-1").is_none(),
        "no catcher under a free card"
    );
    assert!(
        rig.comp.named("bingux-cards DP-1").is_some(),
        "it has a group of its own"
    );
    rig.shell.close_all_popups(rig.now);
    rig.turn();
    assert!(
        rig.shell.open_popups().contains(&id),
        "close_all_popups leaves a free card"
    );
    rig.shell.close_popup(id, rig.now);
    rig.turn();
    assert!(
        rig.comp.named("bingux-cards DP-1").is_none(),
        "the group goes with the last card"
    );
}

#[test]
fn a_free_card_that_asks_for_the_keyboard_has_it_with_no_catcher_and_gives_it_back() {
    // A dialog that the desktop stays usable beside: the keyboard is the card's while it is up, nothing catches a click outside.
    let mut popups = with_popup(|| PopupSpec {
        keyboard: true,
        ..free_card()
    });
    let (id, node) = popups.open();
    let window = popups.window;
    let rig = &mut popups.rig;
    assert_eq!(rig.stage().focus(), Some(node), "the card has the keyboard");
    assert!(
        rig.comp.named("bingux-popups-catcher DP-1").is_none(),
        "and still no catcher under it"
    );
    rig.shell.close_popup(id, rig.now);
    rig.turn();
    assert_eq!(
        rig.stage().focus(),
        Some(Nid(window)),
        "the window that had the keyboard has it again"
    );
}

#[test]
fn a_free_card_is_moved_by_id_in_global_pixels() {
    let mut popups = with_popup(free_card);
    let (id, node) = popups.open();
    popups.rig.shell.handle().set_popup_number(id, "x", 1600.0);
    popups.rig.turn();
    assert_eq!(popups.rig.shell.popup_rect(id).map(|r| r.x), Some(1600.0));
    assert_eq!(card_of(&popups.rig, node).0, 1600.0);
}

fn clipped_card() -> PopupSpec {
    let mut spec = free_card();
    spec.clip = Some(Rect::new(1524.0, 40.0, 396.0, 300.0));
    spec
}

#[test]
fn a_clipped_card_sits_in_a_clipping_group_and_is_still_placed_in_global_pixels() {
    let mut popups = with_popup(clipped_card);
    let (id, node) = popups.open();
    let group = Nid(popups
        .rig
        .comp
        .named(&format!("card#{} clip", id.0))
        .expect("a group of its own"));
    assert_eq!(
        rect_of(&popups.rig, group),
        (1524.0, 40.0, 396.0, 300.0),
        "the group is the clip"
    );
    assert_eq!(
        popups.rig.comp.value(group.0, "clip"),
        Some(MirrorValue::Bool(true))
    );
    assert_eq!(
        card_of(&popups.rig, node).0,
        1500.0 - 1524.0,
        "the card's place is the group's"
    );
    popups.rig.shell.handle().set_popup_number(id, "y", 60.0);
    popups.rig.turn();
    assert_eq!(card_of(&popups.rig, node).1, 60.0 - 40.0);
    assert_eq!(popups.rig.shell.popup_rect(id).map(|r| r.y), Some(60.0));
}

#[test]
fn a_hidden_popup_is_neither_drawn_nor_hit_and_comes_back_where_it_was() {
    let mut popups = with_popup(free_card);
    let (id, node) = popups.open();
    let place = card_of(&popups.rig, node);
    assert!(visible_of(&popups.rig, node));
    popups.rig.shell.handle().set_popup_visible(id, false);
    popups.rig.turn();
    assert!(!visible_of(&popups.rig, node));
    popups.rig.shell.handle().set_popup_visible(id, true);
    popups.rig.turn();
    assert!(visible_of(&popups.rig, node));
    assert_eq!(card_of(&popups.rig, node), place);
}

#[test]
fn a_clip_that_only_changes_size_leaves_the_card_and_one_that_moves_writes_it_again() {
    let mut popups = with_popup(clipped_card);
    let (id, node) = popups.open();
    let group = Nid(popups
        .rig
        .comp
        .named(&format!("card#{} clip", id.0))
        .expect("a group of its own"));
    let handle = popups.rig.shell.handle();
    handle.set_popup_clip(id, Rect::new(1524.0, 40.0, 396.0, 120.0));
    popups.rig.turn();
    assert_eq!(rect_of(&popups.rig, group), (1524.0, 40.0, 396.0, 120.0));
    assert_eq!(card_of(&popups.rig, node).0, -24.0);
    handle.set_popup_clip(id, Rect::new(1500.0, 30.0, 420.0, 120.0));
    popups.rig.turn();
    assert_eq!(card_of(&popups.rig, node).0, 0.0);
    assert_eq!(card_of(&popups.rig, node).1, 10.0);
}

#[test]
fn the_groups_of_free_cards_take_no_input_however_the_clip_and_the_place_change_after_they_open() {
    // Gnoblin gives the topmost node under the pointer the hit, a group among them: a card's clip group that took input
    // would hold the presses of every card drawn under it. Whatever the opener does to the clip and the place of a card
    // after it opened, the groups stay out of the way and the card's own rectangle is where it is drawn.
    let mut popups = with_popup(clipped_card);
    let (id, node) = popups.open();
    let group = Nid(popups
        .rig
        .comp
        .named(&format!("card#{} clip", id.0))
        .expect("a group of its own"));
    let cards = popups
        .rig
        .comp
        .named("bingux-cards DP-1")
        .expect("the cards' group");
    let handle = popups.rig.shell.handle();
    handle.set_popup_clip(id, Rect::new(1524.0, 40.0, 396.0, 700.0));
    handle.set_popup_number(id, "y", 300.0);
    handle.resize_popup(id, (384.0, 148.0));
    popups.rig.turn();
    assert_eq!(rect_of(&popups.rig, group), (1524.0, 40.0, 396.0, 700.0));
    assert_eq!(
        card_of(&popups.rig, node),
        (-24.0, 260.0, 384.0, 148.0),
        "drawn where the opener put it, inside the clip"
    );
    for (what, group) in [
        ("the card's clip group", group.0),
        ("the cards' group", cards),
    ] {
        assert_eq!(
            popups.rig.comp.value(group, "input"),
            Some(MirrorValue::Bool(false)),
            "{what} takes no input"
        );
    }
}

#[test]
fn the_clipping_group_goes_with_its_card_and_every_free_group_clips_to_its_output() {
    let mut popups = with_popup(clipped_card);
    let (id, _) = popups.open();
    let name = format!("card#{} clip", id.0);
    let cards = popups
        .rig
        .comp
        .named("bingux-cards DP-1")
        .expect("the cards' group");
    assert_eq!(
        popups.rig.comp.value(cards, "clip"),
        Some(MirrorValue::Bool(true)),
        "a card never shows past its output"
    );
    popups.rig.shell.close_popup(id, popups.rig.now);
    popups.rig.turn();
    assert!(popups.rig.comp.named(&name).is_none());
}

// ---- nodes that leave the tree ----------------------------------------------------------------------------------------------

/// Makes `node` owe a frame whose picture differs, as input or a wake would.
fn owe_frame(rig: &mut Rig, seen: &Rc<RefCell<Seen>>, node: Nid) {
    seen.borrow_mut().damage = Some(vec![[0, 0, 2, 2]]);
    rig.shell.handle().repaint(node);
}

fn picture_warnings(rig: &Rig) -> usize {
    rig.warnings()
        .iter()
        .filter(|line| line.contains("a picture could not be written"))
        .count()
}

fn leaving_warnings(rig: &Rig) -> usize {
    rig.warnings()
        .iter()
        .filter(|line| line.contains("left the tree"))
        .count()
}

#[test]
fn a_surface_whose_node_leaves_the_tree_is_made_again_once_and_the_old_node_is_never_written_to() {
    // Both ways the shell can learn it: the stage says the node left, or it only refuses the first write as `no such node`.
    for tells_gone in [true, false] {
        let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
        if !tells_gone {
            rig.stage().stop_telling_gone();
        }
        let seen = Rc::new(RefCell::new(Seen::default()));
        rig.shell.add_surface(bar_spec(), probe_factory(&seen));
        rig.start();
        rig.turn();
        let old = rig.node("bar DP-1");
        let resizes = seen.borrow().resizes.len();

        rig.comp.destroy(old.0);
        owe_frame(&mut rig, &seen, old);
        rig.comp.clear_sent();
        for _ in 0..120 {
            rig.advance(FRAME);
        }

        let new = rig.node("bar DP-1");
        assert_ne!(
            new, old,
            "(tells {tells_gone}) the surface has a node of its own again"
        );
        assert_eq!(
            rig.stage().picture_writes(old),
            0,
            "(tells {tells_gone}) nothing is written to a node that is gone"
        );
        assert_eq!(
            rig.stage().picture_writes(new),
            1,
            "(tells {tells_gone}) the new node got its picture once, and no frame since"
        );
        assert_eq!(
            seen.borrow().resizes.len(),
            resizes + 1,
            "(tells {tells_gone}) one content was made for it"
        );
        assert_eq!(
            picture_warnings(&rig),
            0,
            "(tells {tells_gone}) no warning per frame"
        );
        assert_eq!(
            leaving_warnings(&rig),
            1,
            "(tells {tells_gone}) one line says it"
        );
        assert_eq!(
            reserve_of(&rig, DP1),
            [32.0, 0.0, 0.0, 0.0],
            "(tells {tells_gone}) the room is still reserved"
        );
        assert_eq!(
            rig.shell.next_wake(),
            None,
            "(tells {tells_gone}) the shell is idle"
        );
    }
}

#[test]
fn a_popup_whose_node_leaves_the_tree_is_closed_and_the_old_node_is_never_written_to() {
    for tells_gone in [true, false] {
        let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
        if !tells_gone {
            rig.stage().stop_telling_gone();
        }
        let seen = Rc::new(RefCell::new(Seen::default()));
        let id = rig
            .shell
            .handle()
            .open_popup(plain_popup(), Box::new(Probe::new(&seen)));
        rig.start();
        rig.turn();
        let node = rig.shell.popup_node(id).expect("the popup's node");

        rig.comp.destroy(node.0);
        owe_frame(&mut rig, &seen, node);
        rig.comp.clear_sent();
        for _ in 0..120 {
            rig.advance(FRAME);
        }

        assert!(
            rig.shell.open_popups().is_empty(),
            "(tells {tells_gone}) a popup with no node is closed"
        );
        assert_eq!(
            rig.stage().any_picture_writes(),
            0,
            "(tells {tells_gone}) nothing was written"
        );
        assert!(
            rig.comp.named("bingux-popups DP-1").is_none(),
            "(tells {tells_gone}) its layer goes with its last popup"
        );
        assert_eq!(
            picture_warnings(&rig),
            0,
            "(tells {tells_gone}) no warning per frame"
        );
        assert_eq!(
            leaving_warnings(&rig),
            1,
            "(tells {tells_gone}) one line says it"
        );
        assert_eq!(
            rig.shell.next_wake(),
            None,
            "(tells {tells_gone}) the shell is idle"
        );
    }
}

#[test]
fn the_node_the_popups_sit_in_leaves_the_tree_and_the_next_popup_gets_a_new_one() {
    for free in [false, true] {
        let mut popups = with_popup(move || {
            let mut spec = plain_popup();
            spec.free = free;
            spec
        });
        let (id, node) = popups.open();
        let group_name = if free {
            "bingux-cards DP-1"
        } else {
            "bingux-popups DP-1"
        };
        let group = popups.rig.node(group_name);

        popups.rig.comp.destroy(group.0);
        popups.rig.comp.clear_sent();
        popups.rig.turn();
        popups.rig.advance(Duration::from_millis(31));
        assert!(
            popups.rig.shell.open_popups().is_empty(),
            "(free {free}) the popups of a group that is gone are closed"
        );
        assert!(!popups.rig.comp.exists(node.0));
        assert_eq!(
            popups.rig.stage().any_picture_writes(),
            0,
            "(free {free}) nothing was written"
        );
        assert_eq!(picture_warnings(&popups.rig), 0);
        let _ = id;

        let (again, fresh) = popups.open();
        let regroup = popups.rig.node(group_name);
        assert_ne!(
            regroup, group,
            "(free {free}) the next popup sits in a group of its own"
        );
        assert_ne!(fresh, node);
        assert!(popups.rig.shell.open_popups().contains(&again));
        assert!(
            popups.rig.stage().picture_writes(fresh) >= 1,
            "(free {free}) and is drawn"
        );
    }
}

// ---- the keyboard is the popup's only once the compositor has answered ------------------------------------------------------

/// A popup whose hooks write what they hear into `heard`, and a compositor that answers nothing until the test releases it:
/// taking the keyboard is a write of the seat's `focus`, and a write is a request that waits behind the transaction in flight.
fn with_keyboard_hooks(keyboard: bool) -> (Popups, Rc<RefCell<Vec<&'static str>>>) {
    let heard = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&heard);
    let popups = with_popup(move || {
        let (opened, given) = (Rc::clone(&log), Rc::clone(&log));
        PopupSpec {
            keyboard,
            hooks: bingux_shell_host::Hooks {
                on_open: Some(Rc::new(move || opened.borrow_mut().push("open"))),
                on_keyboard: Some(Rc::new(move || given.borrow_mut().push("keyboard"))),
                ..bingux_shell_host::Hooks::default()
            },
            ..plain_popup()
        }
    });
    popups.rig.comp.hold();
    (popups, heard)
}

/// Lets the compositor answer what it holds, as many rounds as the shell's writes take to all be answered.
fn answer_all(rig: &mut Rig) {
    for _ in 0..4 {
        rig.comp.release();
        rig.turn();
    }
}

#[test]
fn a_popup_is_told_it_has_the_keyboard_only_once_the_compositor_has_answered_the_write() {
    let (mut popups, heard) = with_keyboard_hooks(true);
    pointer(&popups.rig, popups.bar, "press", 5.0, 5.0, 0x110);
    popups.rig.turn();
    let id = popups.opened.borrow().expect("a popup id");
    assert_eq!(
        *heard.borrow(),
        ["open"],
        "the popup is up, and the compositor has heard nothing of the keyboard"
    );
    assert!(
        popups.rig.shell.popup_node(id).is_some() && popups.rig.shell.open_popups() == [id],
        "the host made the popup"
    );

    answer_all(&mut popups.rig);
    assert_eq!(
        *heard.borrow(),
        ["open", "keyboard"],
        "told once, after the answer"
    );
    let node = popups.rig.shell.popup_node(id).expect("the popup's node");
    assert_eq!(popups.rig.stage().focus(), Some(node));
    assert_eq!(popups.rig.warnings(), Vec::<String>::new());
}

#[test]
fn a_popup_that_takes_no_keyboard_is_never_told_it_has_it() {
    let (mut popups, heard) = with_keyboard_hooks(false);
    pointer(&popups.rig, popups.bar, "press", 5.0, 5.0, 0x110);
    popups.rig.turn();
    answer_all(&mut popups.rig);
    assert_eq!(*heard.borrow(), ["open"]);
}

#[test]
fn a_popup_that_closes_before_the_compositor_answers_is_never_told_it_has_the_keyboard() {
    let (mut popups, heard) = with_keyboard_hooks(true);
    pointer(&popups.rig, popups.bar, "press", 5.0, 5.0, 0x110);
    popups.rig.turn();
    let id = popups.opened.borrow().expect("a popup id");
    let node = popups.rig.shell.popup_node(id).expect("the popup's node");
    popups.rig.comp.key(node.0, "Escape", "", true);
    popups.rig.turn();
    assert!(
        popups.rig.shell.open_popups().is_empty(),
        "Escape closed it"
    );
    answer_all(&mut popups.rig);
    assert_eq!(*heard.borrow(), ["open"]);
    assert_eq!(popups.rig.warnings(), Vec::<String>::new());
}

#[test]
fn the_keyboard_is_written_again_when_the_compositor_answers_without_holding_it() {
    let (mut popups, heard) = with_keyboard_hooks(true);
    pointer(&popups.rig, popups.bar, "press", 5.0, 5.0, 0x110);
    popups.rig.turn();
    let id = popups.opened.borrow().expect("a popup id");
    popups.rig.comp.release();
    // The compositor took the write and then published the focus on no node (its own publish crossing the write).
    popups
        .rig
        .comp
        .external_set(SEAT, "focus", MirrorValue::Node(0));
    popups.rig.turn();
    assert_eq!(
        *heard.borrow(),
        ["open"],
        "the compositor's answer does not say the popup has the keyboard"
    );
    answer_all(&mut popups.rig);
    assert_eq!(*heard.borrow(), ["open", "keyboard"]);
    let node = popups.rig.shell.popup_node(id).expect("the popup's node");
    assert_eq!(popups.rig.stage().focus(), Some(node));
    let warnings = popups.rig.warnings();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].contains("did not keep the keyboard"),
        "{warnings:?}"
    );
}

// ---- mounted contents ----------------------------------------------------------------------------------------------------

const WINDOW: u64 = 60;

fn titlebar_spec(rig: &Rig) -> MountSpec {
    let mut spec = MountSpec::new("titlebar", Nid(WINDOW), (400.0, 33.0));
    spec.set = vec![
        ("placement", bingux_shell_host::stage::Val::from("frame")),
        ("x", bingux_shell_host::stage::Val::Num(0.0)),
        ("y", bingux_shell_host::stage::Val::Num(-33.0)),
    ];
    let _ = rig;
    spec
}

#[test]
fn a_content_is_mounted_on_a_node_under_a_node_the_host_does_not_own() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    rig.comp.create_window(WINDOW, "Terminal", "term");
    rig.start();
    let seen = Rc::new(RefCell::new(Seen::default()));
    let made: Rc<RefCell<Option<Nid>>> = Rc::default();
    let mut spec = titlebar_spec(&rig);
    let told = Rc::clone(&made);
    spec.on_node = Some(Rc::new(move |node| *told.borrow_mut() = Some(node)));
    let handle = rig.shell.handle();
    handle.mount(spec, Box::new(Probe::new(&seen)));
    rig.turn();

    let node = made
        .borrow()
        .unwrap_or_else(|| panic!("the plugin was told the node: {:?}", rig.warnings()));
    assert_eq!(rig.comp.parent_of(node.0), Some(WINDOW), "under the window");
    assert_eq!(text(&rig, node, "placement"), "frame");
    assert_eq!(rect_of(&rig, node), (0.0, -33.0, 400.0, 33.0));
    let picture = picture(&mut rig, node);
    assert_eq!((picture.width, picture.height), (400, 33));
    assert_eq!(
        seen.borrow()
            .resizes
            .first()
            .map(|(w, h, s, _)| (*w, *h, *s)),
        Some((400.0, 33.0, 1.0))
    );
    assert_eq!(rig.warnings(), Vec::<String>::new());
    let writes = rig.stage().picture_writes(node);
    rig.advance(Duration::from_millis(100));
    assert_eq!(
        rig.stage().picture_writes(node),
        writes,
        "a mounted content at rest writes nothing"
    );
}

#[test]
fn a_mounted_content_hears_the_pointer_follows_its_nodes_scale_and_is_resized_by_its_plugin() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    rig.comp.create_window(WINDOW, "Terminal", "term");
    rig.start();
    let seen = Rc::new(RefCell::new(Seen::default()));
    let made: Rc<RefCell<Option<Nid>>> = Rc::default();
    let mut spec = titlebar_spec(&rig);
    let told = Rc::clone(&made);
    spec.on_node = Some(Rc::new(move |node| *told.borrow_mut() = Some(node)));
    let handle = rig.shell.handle();
    let id = handle.mount(spec, Box::new(Probe::new(&seen)));
    rig.turn();
    let node = made
        .borrow()
        .unwrap_or_else(|| panic!("the node: {:?}", rig.warnings()));

    pointer(&rig, node, "press", 12.0, 6.0, 0x110);
    rig.turn();
    assert_eq!(
        seen.borrow().inputs.last(),
        Some(&Input::PointerButton {
            x: 12.0,
            y: 6.0,
            button: Button::Left,
            pressed: true
        })
    );

    rig.comp
        .external_set(node.0, "buffer_scale", MirrorValue::Double(2.0));
    rig.turn();
    assert_eq!(
        picture(&mut rig, node).width,
        800,
        "the picture follows the node's scale at once"
    );
    assert_eq!(
        seen.borrow().resizes.last().map(|(_, _, s, _)| *s),
        Some(2.0)
    );

    handle.resize_mount(id, (620.0, 33.0));
    rig.turn();
    assert_eq!(
        rect_of(&rig, node),
        (0.0, -33.0, 620.0, 33.0),
        "the node is as wide as the plugin said"
    );
    let after = picture(&mut rig, node);
    assert_eq!((after.width, after.height), (1240, 66));
    assert_eq!(
        seen.borrow()
            .resizes
            .last()
            .map(|(w, h, s, _)| (*w, *h, *s)),
        Some((620.0, 33.0, 2.0))
    );
}

#[test]
fn a_mounted_content_goes_with_its_parent_and_when_the_plugin_unmounts_it() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    rig.comp.create_window(WINDOW, "Terminal", "term");
    rig.comp.create_window(WINDOW + 1, "Other", "other");
    rig.start();
    let seen = Rc::new(RefCell::new(Seen::default()));
    let handle = rig.shell.handle();
    let kept = handle.mount(
        MountSpec::new("kept", Nid(WINDOW + 1), (100.0, 20.0)),
        Box::new(Probe::new(&seen)),
    );
    handle.mount(
        MountSpec::new("lost", Nid(WINDOW), (100.0, 20.0)),
        Box::new(Probe::new(&seen)),
    );
    rig.turn();
    assert_eq!(rig.warnings(), Vec::<String>::new(), "the mounts were made");
    let (kept_node, lost_node) = (rig.node("kept#1"), rig.node("lost#2"));
    rig.comp.destroy(WINDOW);
    rig.turn();
    assert!(
        rig.comp.named("lost#2").is_none(),
        "the node went with its window"
    );
    assert_eq!(
        rect_of(&rig, kept_node).2,
        100.0,
        "the other mount is untouched"
    );
    handle.unmount(kept);
    rig.turn();
    assert!(
        rig.comp.named("kept#1").is_none(),
        "an unmounted content's node is destroyed"
    );
    let _ = lost_node;
    assert_eq!(rig.warnings(), Vec::<String>::new());
}

#[test]
fn a_content_that_says_a_frame_is_due_now_is_ticked_in_the_turn_that_asks() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let seen = Rc::new(RefCell::new(Seen::default()));
    rig.shell.add_surface(bar_spec(), probe_factory(&seen));
    rig.start();
    rig.turn();
    let ticks = seen.borrow().ticks;
    // The turn's instant is taken before the content is asked, so the instant the content answers is later than it.
    seen.borrow_mut().due_now = true;
    rig.now = Instant::now();
    rig.turn();
    assert!(
        seen.borrow().ticks > ticks,
        "a content that animates was not ticked: its frame was due only at the instant of the look"
    );
}
