//! Contract tests of cover surfaces and click catchers: what a wallpaper needs of the host.
//!
//! A cover surface is a frame that clips to the output, a layer in it that motion is played on, and a buffer node per tile of the
//! picture; a surface that does not draw is a one pixel picture stretched over its node.
#![allow(clippy::type_complexity)]
mod support;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_shell_host::{
    Anchor, Attach, Band, Caps, Content, Curve, Damage, Frame, Input, Nid, Rect, Size, SurfaceSpec,
    Zoom,
};
use gnoblin_tree_client::tree_mirror::{MirrorValue, TxOp};
use support::Rig;

const SMALL: u64 = 30;
const BIG: u64 = 31;

const ALL: Anchor = Anchor {
    top: true,
    right: true,
    bottom: true,
    left: true,
};

/// What the content of each tile was told and made.
#[derive(Default)]
struct Log {
    attached: Vec<(Nid, Nid, Rect)>,
    resizes: Vec<(f64, f64, f64)>,
    renders: usize,
}

struct Tile {
    log: Rc<RefCell<Log>>,
}

impl Content for Tile {
    fn resize(&mut self, width: f64, height: f64, scale: f64, _caps: &Caps) {
        self.log.borrow_mut().resizes.push((width, height, scale));
    }

    fn input(&mut self, _input: &Input) {}

    fn next_frame_due(&self) -> Option<Instant> {
        None
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        self.log.borrow_mut().renders += 1;
        frame.rows_mut().fill(255);
        Damage::full(frame)
    }
}

fn cover(name: &str, log: &Rc<RefCell<Log>>) -> (SurfaceSpec, bingux_shell_host::Factory) {
    let mut spec = SurfaceSpec::new(name, Band::Background, ALL, Size::default());
    spec.cover = true;
    spec.input = false;
    let log = Rc::clone(log);
    let factory: bingux_shell_host::Factory = Box::new(move |attach: &Attach| {
        log.borrow_mut()
            .attached
            .push((attach.node, attach.stack, attach.tile));
        Box::new(Tile {
            log: Rc::clone(&log),
        })
    });
    (spec, factory)
}

fn rig(outputs: &[(u64, &str, (f64, f64, f64, f64), f64)]) -> Rig {
    Rig::new(outputs)
}

fn text(rig: &Rig, node: Nid, key: &str) -> String {
    match rig.comp.value(node.0, key) {
        Some(MirrorValue::Text(text)) => text,
        other => panic!("{key} of {node:?} is {other:?}"),
    }
}

#[test]
fn a_cover_surface_is_a_clipping_frame_a_layer_and_one_tile_at_the_outputs_pixels_when_it_is_1080p_or_less()
 {
    let mut rig = rig(&[
        (SMALL, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0),
        (BIG, "DP-2", (1920.0, 0.0, 1000.0, 500.0), 2.0),
    ]);
    let log = Rc::new(RefCell::new(Log::default()));
    let (spec, factory) = cover("wp", &log);
    let surface = rig.shell.add_surface(spec, factory);
    rig.start();
    // A turn writes about two million pixels of pictures, and the two outputs have that much each.
    for _ in 0..4 {
        rig.turn();
    }

    let frame = rig.node("wp DP-1 frame");
    let layer = rig.node("wp DP-1 layer");
    assert_eq!(rig.shell.surface_node(surface, Nid(SMALL)), Some(frame));
    assert_eq!(rig.shell.surface_layer(surface, Nid(SMALL)), Some(layer));
    assert_eq!(text(&rig, frame, "band"), "background");
    assert_eq!(
        rig.comp.value(frame.0, "clip"),
        Some(MirrorValue::Bool(true)),
        "the frame clips what a zoom pushes past the output's edge"
    );
    let n = |node: Nid, key: &str| rig.comp.number(node.0, key);
    assert_eq!(
        (
            n(frame, "x"),
            n(frame, "y"),
            n(frame, "width"),
            n(frame, "height")
        ),
        (0.0, 0.0, 1920.0, 1080.0)
    );
    let second = rig.node("wp DP-2 frame");
    assert_eq!(
        (n(second, "x"), n(second, "width"), n(second, "height")),
        (1920.0, 1000.0, 500.0),
        "each output has a frame of its own at its place"
    );

    let tiles = rig.shell.surface_tiles(surface, Nid(SMALL));
    assert_eq!(tiles.len(), 1);
    assert_eq!(tiles[0].1, Rect::new(0.0, 0.0, 1920.0, 1080.0));
    assert_eq!(
        rig.comp.value(tiles[0].0.0, "input"),
        Some(MirrorValue::Bool(false)),
        "a picture that takes no input is skipped by the pointer"
    );
    let picture = rig.stage().picture(tiles[0].0).expect("a picture");
    assert_eq!((picture.width, picture.height), (1920, 1080));
    let tiles = rig.shell.surface_tiles(surface, Nid(BIG));
    let picture = rig.stage().picture(tiles[0].0).expect("a picture");
    assert_eq!(
        (picture.width, picture.height),
        (2000, 1000),
        "at scale 2 the picture is the output's own pixels"
    );
    assert!(
        log.borrow()
            .attached
            .iter()
            .all(|(node, _, _)| *node == layer || *node == rig.node("wp DP-2 layer"))
            && !log.borrow().attached.is_empty(),
        "a content is told the layer to play motion on"
    );
    assert!(
        log.borrow()
            .attached
            .iter()
            .any(|(_, stack, _)| *stack == frame)
    );
    assert_eq!(rig.warnings(), Vec::<String>::new());
}

#[test]
fn an_output_over_1080p_is_cut_into_tiles_each_at_full_resolution() {
    let mut rig = rig(&[(SMALL, "DP-1", (0.0, 0.0, 5120.0, 2880.0), 1.0)]);
    let log = Rc::new(RefCell::new(Log::default()));
    let (spec, factory) = cover("wp", &log);
    let surface = rig.shell.add_surface(spec, factory);
    rig.start();

    // A turn writes about a million pixels of pictures and leaves the rest to the next one.
    for _ in 0..60 {
        rig.turn();
    }
    let tiles = rig.shell.surface_tiles(surface, Nid(SMALL));
    assert!(tiles.len() > 1, "{tiles:?}");
    assert!(
        tiles
            .iter()
            .all(|(_, rect)| rect.width * rect.height <= 2_300_000.0),
        "a write copies a whole picture, so a tile is at most about two million pixels: {tiles:?}"
    );
    let mut covered = 0.0;
    for (node, rect) in &tiles {
        let picture = rig.stage().picture(*node).expect("a picture");
        assert_eq!(
            (f64::from(picture.width), f64::from(picture.height)),
            (rect.width, rect.height),
            "nothing is made smaller: one pixel per pixel of the output at scale 1"
        );
        assert_eq!(
            (rig.comp.number(node.0, "x"), rig.comp.number(node.0, "y")),
            (rect.x, rect.y),
            "a tile sits at its piece of the layer"
        );
        covered += rect.width * rect.height;
    }
    assert_eq!(covered, 5120.0 * 2880.0);
    assert_eq!(
        log.borrow().attached.len(),
        tiles.len(),
        "a content for each tile"
    );
    assert_eq!(rig.warnings(), Vec::<String>::new());
}

#[test]
fn a_zoom_sets_the_scale_and_plays_it_as_a_timed_write_about_the_layer() {
    let mut rig = rig(&[(SMALL, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let log = Rc::new(RefCell::new(Log::default()));
    let (spec, factory) = cover("wp", &log);
    let surface = rig.shell.add_surface(spec, factory);
    rig.start();
    let layer = rig
        .shell
        .surface_layer(surface, Nid(SMALL))
        .expect("a layer");
    rig.comp.clear_sent();

    let handle = rig.shell.handle();
    handle.set_number(layer, "opacity", 0.0);
    handle.zoom(
        layer,
        Zoom {
            from: 1.06,
            to: 1.0,
            seconds: 1.1,
            delay: 0.0,
            curve: Curve::OutCubic,
        },
    );
    rig.turn();
    assert_eq!(rig.comp.number(layer.0, "opacity"), 0.0);
    let timed: Vec<(Vec<f64>, f64, Vec<f64>)> = rig
        .comp
        .ops()
        .into_iter()
        .filter_map(|op| match op {
            TxOp::Set {
                node,
                key,
                value: MirrorValue::List(to),
                seconds: Some(seconds),
                samples,
                ..
            } if node == layer.0 && key == "scale" => {
                Some((to, seconds, samples.unwrap_or_default()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(timed.len(), 1, "{timed:?}");
    assert_eq!(timed[0].0, vec![1.0, 1.0, 1.0]);
    assert_eq!(timed[0].1, 1.1);
    assert_eq!(timed[0].2.first(), Some(&0.0));
    assert_eq!(timed[0].2.last(), Some(&1.0));
    assert!(
        timed[0].2.windows(2).all(|pair| pair[0] <= pair[1]),
        "out cubic never goes back"
    );
    assert_eq!(rig.warnings(), Vec::<String>::new());

    handle.set_scale(layer, 1.0);
    rig.turn();
    assert_eq!(rig.warnings(), Vec::<String>::new());
}

#[test]
fn raising_a_frame_puts_it_over_the_others_of_its_band() {
    let mut rig = rig(&[(SMALL, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let log = Rc::new(RefCell::new(Log::default()));
    let (first, factory) = cover("first", &log);
    let one = rig.shell.add_surface(first, factory);
    let (second, factory) = cover("second", &log);
    let two = rig.shell.add_surface(second, factory);
    rig.start();
    let (a, b) = (
        rig.shell.surface_node(one, Nid(SMALL)).expect("a frame"),
        rig.shell.surface_node(two, Nid(SMALL)).expect("a frame"),
    );
    let order = |rig: &Rig| -> Vec<u64> {
        rig.comp
            .children(support_root())
            .into_iter()
            .filter(|id| *id == a.0 || *id == b.0)
            .collect()
    };
    assert_eq!(order(&rig), [a.0, b.0]);
    rig.shell.handle().raise(a);
    rig.turn();
    assert_eq!(
        order(&rig),
        [b.0, a.0],
        "the raised frame is last, so drawn over"
    );
    assert_eq!(rig.warnings(), Vec::<String>::new());
}

fn support_root() -> u64 {
    gnoblin_testkit::compositor::ROOT
}

#[test]
fn a_surface_that_does_not_draw_is_one_transparent_pixel_over_its_node_that_takes_input() {
    let mut rig = rig(&[(SMALL, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 2.0)]);
    let log = Rc::new(RefCell::new(Log::default()));
    let mut spec = SurfaceSpec::new("catcher", Band::Background, ALL, Size::default());
    spec.draws = false;
    let factory: bingux_shell_host::Factory = {
        let log = Rc::clone(&log);
        Box::new(move |_: &Attach| {
            Box::new(Tile {
                log: Rc::clone(&log),
            })
        })
    };
    let surface = rig.shell.add_surface(spec, factory);
    rig.start();
    let node = rig.shell.surface_node(surface, Nid(SMALL)).expect("a node");
    let picture = rig.stage().picture(node).expect("a picture");
    assert_eq!((picture.width, picture.height), (1, 1));
    assert_eq!(rig.comp.number(node.0, "width"), 1920.0);
    assert_eq!(
        rig.comp.value(node.0, "input"),
        Some(MirrorValue::Bool(true))
    );
    assert_eq!(log.borrow().renders, 0, "a catcher is never asked to draw");
    assert_eq!(log.borrow().resizes, vec![(1920.0, 1080.0, 2.0)]);
    assert_eq!(rig.warnings(), Vec::<String>::new());
}

#[test]
fn a_cover_surface_goes_with_its_output_and_follows_a_resize() {
    let mut rig = rig(&[(SMALL, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let log = Rc::new(RefCell::new(Log::default()));
    let (spec, factory) = cover("wp", &log);
    let surface = rig.shell.add_surface(spec, factory);
    rig.start();
    let frame = rig.node("wp DP-1 frame");

    rig.comp
        .external_set(SMALL, "width", MirrorValue::Double(1280.0));
    rig.comp
        .external_set(SMALL, "height", MirrorValue::Double(720.0));
    rig.turn();
    rig.advance(Duration::from_millis(40));
    let frame_after = rig
        .shell
        .surface_node(surface, Nid(SMALL))
        .expect("a frame");
    assert_eq!(rig.comp.number(frame_after.0, "width"), 1280.0);
    let tiles = rig.shell.surface_tiles(surface, Nid(SMALL));
    assert_eq!(tiles[0].1, Rect::new(0.0, 0.0, 1280.0, 720.0));
    let _ = frame;
    assert_eq!(rig.warnings(), Vec::<String>::new());
}
