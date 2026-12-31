//! Contract tests of the wallpaper plugin: its surface library against Gnoblin's test compositor, with a backend that records
//! what it is asked to decode and a launcher that records what it is asked to start.
//!
//! They assert what pixels cannot show: the bands and nodes on each output, the pictures decoded at each output's own pixels,
//! the compositor-side fades and zoom with their curves and durations, the layer order, a click catcher that takes input, and the
//! menu's place. The compositor applies the real write rules, so a write the schema refuses fails a test with its reason.
#![allow(clippy::type_complexity)]
#[path = "../../../host/tests/support/mod.rs"]
mod support;

use std::cell::RefCell;
use std::io::{BufRead, BufReader};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use bingux_shell_host::Nid;
use bingux_shell_host::ready::Ready;
use bingux_shell_wallpaper::decode::Decoded;
use bingux_shell_wallpaper::menu::Launcher;
use bingux_shell_wallpaper::source::Resolved;
use bingux_shell_wallpaper::stage::Ticket;
use bingux_shell_wallpaper::surface::Backend;
use bingux_shell_wallpaper::{Env, Wallpaper};
use gnoblin_tree_client::tree_mirror::{MirrorValue, TxOp};
use support::Rig;

const ONE: u64 = 30;
const TWO: u64 = 31;

#[derive(Default)]
struct Decodes {
    asked: RefCell<Vec<(Ticket, PathBuf)>>,
}

impl Backend for Decodes {
    fn decode(&self, ticket: Ticket, path: PathBuf) {
        self.asked.borrow_mut().push((ticket, path));
    }
}

#[derive(Default)]
struct Launches {
    started: RefCell<Vec<Vec<String>>>,
}

impl Launcher for Launches {
    fn found(&self, _program: &str) -> bool {
        true
    }

    fn start(&self, command: &[String]) -> Result<(), String> {
        self.started.borrow_mut().push(command.to_vec());
        Ok(())
    }

    fn report(&self, _title: &str, _detail: &str) {}

    fn warn(&self, _message: &str) {}
}

struct Setup {
    rig: Rig,
    wallpaper: Wallpaper,
    decodes: Rc<Decodes>,
    launches: Rc<Launches>,
}

fn env(reduced: bool) -> Env {
    Env {
        continuing: false,
        reduced_motion: reduced,
        settings: "bingux-settings".to_owned(),
    }
}

fn setup(outputs: &[(u64, &str, (f64, f64, f64, f64), f64)], reduced: bool) -> Setup {
    setup_reporting(outputs, reduced, None)
}

fn setup_reporting(
    outputs: &[(u64, &str, (f64, f64, f64, f64), f64)],
    reduced: bool,
    ready: Option<Ready>,
) -> Setup {
    let mut rig = Rig::new(outputs);
    let decodes = Rc::new(Decodes::default());
    let launches = Rc::new(Launches::default());
    let wallpaper = Wallpaper::new(&env(reduced), decodes.clone(), launches.clone(), ready);
    wallpaper.install(&mut rig.shell);
    rig.start();
    rig.turn();
    Setup {
        rig,
        wallpaper,
        decodes,
        launches,
    }
}

/// A picture whose pixel at (x, y) is `[x, y, layer-seed, 255]` (mod 256), so a tile's crop can be told by its first pixel.
fn picture(width: u32, height: u32, seed: u8) -> Arc<Decoded> {
    let mut rows = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height {
        for x in 0..width {
            rows.extend_from_slice(&[x as u8, y as u8, seed, 255]);
        }
    }
    Arc::new(Decoded {
        width,
        height,
        rows,
    })
}

impl Setup {
    fn show(&mut self, path: &str) {
        self.wallpaper
            .resolved(Resolved::File(PathBuf::from(path)), self.rig.now);
        self.rig.turn();
    }

    /// Answers each decode asked for since the last call with a picture of the size asked, seeded by the file's name.
    fn answer(&mut self) {
        let asked: Vec<(Ticket, PathBuf)> = self.decodes.asked.borrow_mut().drain(..).collect();
        for (ticket, path) in asked {
            let seed = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .and_then(|stem| stem.parse::<u8>().ok())
                .unwrap_or(0);
            self.wallpaper.decoded(
                ticket,
                Ok(picture(ticket.pixels.0, ticket.pixels.1, seed)),
                self.rig.now,
            );
        }
        self.rig.turn();
    }

    fn node(&self, name: &str) -> Nid {
        self.rig.node(name)
    }
}

/// The timed writes of one property of a node, as (value, seconds, samples).
fn timed(rig: &Rig, node: Nid, key: &str) -> Vec<(Vec<f64>, f64, Vec<f64>)> {
    rig.comp
        .ops()
        .into_iter()
        .filter_map(|op| match op {
            TxOp::Set {
                node: n,
                key: k,
                value,
                seconds: Some(seconds),
                samples,
                ..
            } if n == node.0 && k == key => {
                let to = match value {
                    MirrorValue::Double(to) => vec![to],
                    MirrorValue::List(list) => list,
                    other => panic!("{other:?}"),
                };
                Some((to, seconds, samples.unwrap_or_default()))
            }
            _ => None,
        })
        .collect()
}

/// The premultiplied rows of the last picture written to a buffer node. The test compositor keeps only the header of a
/// picture, so the bytes come from what was sent.
fn rows(rig: &Rig, node: Nid) -> (u32, u32, Vec<u8>) {
    let bytes = rig
        .comp
        .ops()
        .into_iter()
        .rev()
        .find_map(|op| match op {
            TxOp::Set {
                node: n,
                key,
                value: MirrorValue::Bytes(bytes),
                ..
            } if n == node.0 && key == "pixels" => Some(bytes),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no picture was written to {node:?}"));
    let word = |at: usize| u32::from_le_bytes(bytes[at * 4..at * 4 + 4].try_into().expect("four"));
    let header = 4 + word(3) as usize * 4;
    (word(1), word(2), bytes[header * 4..].to_vec())
}

fn pixel(rows: &(u32, u32, Vec<u8>), x: u32, y: u32) -> [u8; 4] {
    let at = ((y * rows.0 + x) * 4) as usize;
    [rows.2[at], rows.2[at + 1], rows.2[at + 2], rows.2[at + 3]]
}

fn near(samples: &[f64], at: f64) -> f64 {
    samples[((samples.len() - 1) as f64 * at).round() as usize]
}

#[test]
fn each_output_has_two_layers_and_a_click_catcher_in_the_background_band() {
    let mut setup = setup(
        &[
            (ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0),
            (TWO, "DP-2", (1920.0, 0.0, 1280.0, 720.0), 2.0),
        ],
        false,
    );
    for output in ["DP-1", "DP-2"] {
        for layer in ["a", "b"] {
            let frame = setup.node(&format!("bingux-wallpaper {layer} {output} frame"));
            assert_eq!(
                setup.rig.comp.value(frame.0, "band"),
                Some(MirrorValue::Text("background".to_owned()))
            );
            assert_eq!(
                setup.rig.comp.value(frame.0, "clip"),
                Some(MirrorValue::Bool(true))
            );
        }
        let desktop = setup.node(&format!("bingux-wallpaper desktop {output}"));
        assert_eq!(
            setup.rig.comp.value(desktop.0, "input"),
            Some(MirrorValue::Bool(true)),
            "the catcher takes the click"
        );
        assert_eq!(
            setup.rig.comp.value(desktop.0, "band"),
            Some(MirrorValue::Text("background".to_owned()))
        );
    }
    assert_eq!(
        setup.rig.stage().reserved(ONE),
        [0; 4],
        "the wallpaper reserves no room"
    );
    assert_eq!(setup.rig.warnings(), Vec::<String>::new());
}

#[test]
fn with_no_picture_set_nothing_is_decoded_and_nothing_is_drawn() {
    let mut setup = setup(&[(ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)], false);
    setup.wallpaper.resolved(Resolved::None, setup.rig.now);
    setup.rig.turn();
    assert!(setup.decodes.asked.borrow().is_empty());
    for layer in ["a", "b"] {
        let tile = setup.node(&format!("bingux-wallpaper {layer} DP-1 tile 0"));
        let picture = rows(&setup.rig, tile);
        assert!(
            picture.2.iter().all(|byte| *byte == 0),
            "layer {layer} is clear"
        );
        let node = setup.node(&format!("bingux-wallpaper {layer} DP-1 layer"));
        assert_eq!(setup.rig.comp.number(node.0, "opacity"), 0.0);
    }
    assert_eq!(setup.rig.warnings(), Vec::<String>::new());
}

#[test]
fn a_picture_is_decoded_at_each_outputs_own_pixels_whatever_its_scale() {
    let mut setup = setup(
        &[
            (ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0),
            (TWO, "DP-2", (1920.0, 0.0, 1280.0, 720.0), 2.0),
        ],
        false,
    );
    setup.show("/pictures/1.png");
    let mut sizes: Vec<(u64, (u32, u32))> = setup
        .decodes
        .asked
        .borrow()
        .iter()
        .map(|(ticket, _)| (ticket.output.0, ticket.pixels))
        .collect();
    sizes.sort_unstable();
    assert_eq!(sizes, [(ONE, (1920, 1080)), (TWO, (2560, 1440))]);
    assert!(
        setup
            .decodes
            .asked
            .borrow()
            .iter()
            .all(|(_, path)| path == &PathBuf::from("/pictures/1.png"))
    );
}

#[test]
fn the_first_show_zooms_out_while_it_fades_in_on_the_new_layer_over_the_other() {
    let mut setup = setup(&[(ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)], false);
    setup.show("/pictures/1.png");
    setup.rig.comp.clear_sent();
    setup.answer();

    let layer = setup.node("bingux-wallpaper b DP-1 layer");
    let fade = timed(&setup.rig, layer, "opacity");
    assert_eq!(fade.len(), 1, "{fade:?}");
    assert_eq!((fade[0].0.clone(), fade[0].1), (vec![1.0], 0.9));
    let zoom = timed(&setup.rig, layer, "scale");
    assert_eq!(zoom.len(), 1, "{zoom:?}");
    assert_eq!((zoom[0].0.clone(), zoom[0].1), (vec![1.0, 1.0, 1.0], 1.1));
    for samples in [&fade[0].2, &zoom[0].2] {
        assert_eq!(samples.first(), Some(&0.0));
        assert_eq!(samples.last(), Some(&1.0));
        // Out cubic: 1 - (1 - t)^3.
        let t = 0.5;
        assert!(
            (near(samples, t) - (1.0 - (1.0 - t).powi(3))).abs() < 0.03,
            "{samples:?}"
        );
    }
    let starts: Vec<MirrorValue> = setup
        .rig
        .comp
        .ops()
        .into_iter()
        .filter_map(|op| match op {
            TxOp::Set {
                node,
                key,
                value,
                seconds: None,
                ..
            } if node == layer.0 && (key == "opacity" || key == "scale") => Some(value),
            _ => None,
        })
        .collect();
    assert!(
        starts.contains(&MirrorValue::Double(0.0))
            && starts.contains(&MirrorValue::List(vec![1.06, 1.06, 1.0])),
        "it starts clear and 6% too big: {starts:?}"
    );
    let tile = setup.node("bingux-wallpaper b DP-1 tile 0");
    let held = rows(&setup.rig, tile);
    assert_eq!((held.0, held.1), (1920, 1080));
    assert_eq!(pixel(&held, 0, 0), [0, 0, 1, 255]);
    assert_eq!(pixel(&held, 300, 5), [300u32 as u8, 5, 1, 255]);
    assert_eq!(setup.rig.warnings(), Vec::<String>::new());
}

#[test]
fn a_change_is_a_600_ms_fade_with_no_zoom_and_the_old_layer_goes_when_it_ends() {
    let mut setup = setup(&[(ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)], false);
    setup.show("/pictures/1.png");
    setup.answer();
    setup.rig.advance(Duration::from_millis(1200));

    setup.show("/pictures/2.png");
    setup.rig.comp.clear_sent();
    setup.answer();
    let layer = setup.node("bingux-wallpaper a DP-1 layer");
    let old = setup.node("bingux-wallpaper b DP-1 layer");
    let fade = timed(&setup.rig, layer, "opacity");
    assert_eq!(fade.len(), 1, "{fade:?}");
    assert_eq!((fade[0].0.clone(), fade[0].1), (vec![1.0], 0.6));
    assert!(
        timed(&setup.rig, layer, "scale").is_empty(),
        "a change does not zoom"
    );
    assert_eq!(
        setup.rig.comp.number(old.0, "opacity"),
        1.0,
        "the old picture stays opaque beneath until the fade is over"
    );

    setup.rig.advance(Duration::from_millis(1100));
    assert_eq!(setup.rig.comp.number(old.0, "opacity"), 0.0);
    let old_tile = setup.node("bingux-wallpaper b DP-1 tile 0");
    assert!(
        rows(&setup.rig, old_tile).2.iter().all(|byte| *byte == 0),
        "and its picture is let go"
    );
    assert_eq!(setup.rig.warnings(), Vec::<String>::new());
}

#[test]
fn the_new_layer_is_raised_over_the_old_one_each_time() {
    let mut setup = setup(&[(ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)], false);
    let order = |setup: &Setup| -> Vec<u64> {
        let frames = [
            setup.node("bingux-wallpaper a DP-1 frame").0,
            setup.node("bingux-wallpaper b DP-1 frame").0,
        ];
        setup
            .rig
            .comp
            .children(gnoblin_testkit::compositor::ROOT)
            .into_iter()
            .filter(|id| frames.contains(id))
            .collect()
    };
    let (a, b) = (
        setup.node("bingux-wallpaper a DP-1 frame").0,
        setup.node("bingux-wallpaper b DP-1 frame").0,
    );
    setup.show("/pictures/1.png");
    setup.answer();
    assert_eq!(order(&setup), [a, b], "the first picture is on b, over a");
    setup.rig.advance(Duration::from_millis(1200));
    setup.show("/pictures/2.png");
    setup.answer();
    assert_eq!(order(&setup), [b, a], "the second is on a, raised over b");
}

#[test]
fn no_picture_clears_both_layers_at_once() {
    let mut setup = setup(&[(ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)], false);
    setup.show("/pictures/1.png");
    setup.answer();
    setup.rig.advance(Duration::from_millis(300));
    setup.wallpaper.resolved(Resolved::None, setup.rig.now);
    setup.rig.turn();
    for layer in ["a", "b"] {
        let node = setup.node(&format!("bingux-wallpaper {layer} DP-1 layer"));
        assert_eq!(setup.rig.comp.number(node.0, "opacity"), 0.0);
        let tile = setup.node(&format!("bingux-wallpaper {layer} DP-1 tile 0"));
        assert!(rows(&setup.rig, tile).2.iter().all(|byte| *byte == 0));
    }
}

#[test]
fn reduced_motion_puts_the_picture_in_place_with_no_timed_write() {
    let mut setup = setup(&[(ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)], true);
    setup.show("/pictures/1.png");
    setup.rig.comp.clear_sent();
    setup.answer();
    let layer = setup.node("bingux-wallpaper b DP-1 layer");
    assert!(timed(&setup.rig, layer, "opacity").is_empty());
    assert!(timed(&setup.rig, layer, "scale").is_empty());
    assert_eq!(setup.rig.comp.number(layer.0, "opacity"), 1.0);
}

#[test]
fn an_output_over_the_limits_gets_tiles_each_cut_from_the_same_picture() {
    let mut setup = setup(&[(ONE, "DP-1", (0.0, 0.0, 5120.0, 2880.0), 1.0)], true);
    setup.show("/pictures/1.png");
    setup.answer();
    // A turn writes about two million pixels of pictures and leaves the rest to the next one.
    for _ in 0..60 {
        setup.rig.turn();
    }
    let mut seen = 0;
    for number in 0..16 {
        let Some(id) = setup
            .rig
            .comp
            .named(&format!("bingux-wallpaper b DP-1 tile {number}"))
        else {
            break;
        };
        seen += 1;
        let node = Nid(id);
        let held = rows(&setup.rig, node);
        let (x, y) = (
            setup.rig.comp.number(id, "x") as u32,
            setup.rig.comp.number(id, "y") as u32,
        );
        assert_eq!(
            pixel(&held, 0, 0),
            [x as u8, y as u8, 1, 255],
            "tile {number} starts at its own corner of the picture"
        );
        assert_eq!(
            pixel(&held, held.0 - 1, held.1 - 1),
            [(x + held.0 - 1) as u8, (y + held.1 - 1) as u8, 1, 255],
            "and ends at its own"
        );
    }
    assert!(seen > 1, "{seen} tiles");
    assert_eq!(setup.decodes.asked.borrow().len(), 0, "answered");
    assert_eq!(setup.rig.warnings(), Vec::<String>::new());
}

#[test]
fn a_change_that_takes_several_turns_to_write_fades_in_only_when_every_tile_shows_the_new_picture()
{
    // 5120x2880 is nine tiles: more than a turn writes, so the new picture reaches them over several turns.
    let mut setup = setup(&[(ONE, "DP-1", (0.0, 0.0, 5120.0, 2880.0), 1.0)], false);
    setup.show("/pictures/1.png");
    setup.answer();
    for _ in 0..60 {
        setup.rig.turn();
    }
    setup.rig.advance(Duration::from_millis(1500));
    setup.show("/pictures/2.png");
    setup.rig.comp.clear_sent();
    setup.answer();
    let layer = setup.node("bingux-wallpaper a DP-1 layer");
    let tiles: Vec<Nid> = (0..16)
        .map_while(|number| {
            setup
                .rig
                .comp
                .named(&format!("bingux-wallpaper a DP-1 tile {number}"))
                .map(Nid)
        })
        .collect();
    assert!(tiles.len() > 4, "{} tiles", tiles.len());
    let mut shown_at = None;
    let mut written_before = 0;
    for turn in 0..80 {
        setup.rig.turn();
        if shown_at.is_none() && !timed(&setup.rig, layer, "opacity").is_empty() {
            shown_at = Some(turn);
            for tile in &tiles {
                let held = rows(&setup.rig, *tile);
                written_before += 1;
                assert_eq!(
                    pixel(&held, 0, 0)[2],
                    2,
                    "the fade began on turn {turn} while a tile still held the old picture"
                );
            }
        }
    }
    assert!(
        shown_at.is_some_and(|turn| turn > 0),
        "the picture took several turns: {shown_at:?}"
    );
    assert_eq!(written_before, tiles.len());
    assert_eq!(setup.rig.warnings(), Vec::<String>::new());
}

#[test]
fn a_new_output_gets_its_own_first_show_with_the_picture_already_chosen() {
    let mut setup = setup(&[(ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)], false);
    setup.show("/pictures/1.png");
    setup.answer();
    setup.rig.advance(Duration::from_millis(1200));
    setup
        .rig
        .comp
        .create_screen(TWO, "DP-2", (1920.0, 0.0, 1280.0, 720.0), false);
    setup.rig.turn();
    setup.rig.advance(Duration::from_millis(40));
    let asked: Vec<u64> = setup
        .decodes
        .asked
        .borrow()
        .iter()
        .map(|(ticket, _)| ticket.output.0)
        .collect();
    assert_eq!(asked, [TWO], "only the new output decodes");
    setup.rig.comp.clear_sent();
    setup.answer();
    let layer = setup.node("bingux-wallpaper b DP-2 layer");
    assert_eq!(
        timed(&setup.rig, layer, "scale").len(),
        1,
        "it zooms in on its own first show"
    );
}

#[test]
fn a_right_press_on_the_bare_desktop_opens_the_menu_where_it_landed_and_not_a_left_one() {
    let mut setup = setup(&[(ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)], true);
    let desktop = setup.node("bingux-wallpaper desktop DP-1");
    setup
        .rig
        .comp
        .pointer(desktop.0, "press", 700.0, 500.0, 0x110);
    setup
        .rig
        .comp
        .pointer(desktop.0, "release", 700.0, 500.0, 0x110);
    setup.rig.turn();
    assert!(
        setup.rig.shell.open_popups().is_empty(),
        "a left press opens nothing"
    );

    setup
        .rig
        .comp
        .pointer(desktop.0, "press", 700.0, 500.0, 0x111);
    for _ in 0..6 {
        setup.rig.advance(Duration::from_millis(50));
    }
    let popups = setup.rig.shell.open_popups();
    assert_eq!(popups.len(), 1, "the menu is up");
    let card = setup.rig.shell.popup_rect(popups[0]).expect("a card");
    assert_eq!(
        (card.x, card.y),
        (700.0, 500.0),
        "its corner is at the pointer"
    );
    assert_eq!(setup.rig.warnings(), Vec::<String>::new());
}

#[test]
fn the_menu_keeps_off_the_bar_the_dock_and_the_edges_and_never_flips() {
    for (press, expect) in [((1900.0, 1070.0), None), ((5.0, 5.0), Some((8.0, 40.0)))] {
        let mut setup = setup(&[(ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)], true);
        let desktop = setup.node("bingux-wallpaper desktop DP-1");
        setup
            .rig
            .comp
            .pointer(desktop.0, "press", press.0, press.1, 0x111);
        for _ in 0..6 {
            setup.rig.advance(Duration::from_millis(50));
        }
        let popups = setup.rig.shell.open_popups();
        assert_eq!(popups.len(), 1);
        let card = setup.rig.shell.popup_rect(popups[0]).expect("a card");
        match expect {
            Some((x, y)) => assert_eq!((card.x, card.y), (x, y)),
            None => {
                assert_eq!(card.right(), 1912.0, "8 px from the right edge");
                assert_eq!(
                    card.bottom(),
                    968.0,
                    "above the dock's room: 1080 - 104 - 8"
                );
            }
        }
    }
}

/// The kinds of the effects on a node, in paint order.
fn effects_of(rig: &Rig, node: Nid) -> Vec<String> {
    match rig.comp.value(node.0, "effects") {
        Some(MirrorValue::Effects(list)) => list.iter().map(|fx| fx.kind.clone()).collect(),
        None => Vec::new(),
        other => panic!("effects are {other:?}"),
    }
}

/// Presses the right button on the bare desktop at (`x`, `y`), lets the menu come up and returns its card's node.
fn open_menu(setup: &mut Setup, x: f64, y: f64) -> Nid {
    let desktop = setup.node("bingux-wallpaper desktop DP-1");
    setup.rig.comp.pointer(desktop.0, "press", x, y, 0x111);
    for _ in 0..8 {
        setup.rig.advance(Duration::from_millis(50));
    }
    let popups = setup.rig.shell.open_popups();
    assert_eq!(popups.len(), 1, "the menu is up");
    setup
        .rig
        .shell
        .popup_node(popups[0])
        .expect("the card's node")
}

/// Sends a key to the card, as the compositor does while the menu holds the keyboard, and lets the menu answer.
fn press_key(rig: &mut Rig, card: Nid, key: &str) {
    rig.comp.key(card.0, key, "", true);
    rig.comp.key(card.0, key, "", false);
    for _ in 0..4 {
        rig.advance(Duration::from_millis(50));
    }
}

/// How light the card is at the right of row `row` (past its label), as the sum of the channels: a lit row has the hover fill.
fn row_weight(rig: &Rig, card: Nid, row: u32) -> u32 {
    let picture = rows(rig, card);
    // Rows are 38 px high and 2 px apart, inside 8 px of card.
    pixel(&picture, 200, 8 + 19 + 40 * row)
        .iter()
        .map(|channel| u32::from(*channel))
        .sum()
}

#[test]
fn the_card_has_four_38_px_rows_a_translucent_fill_the_qml_s_edges_and_a_fade_in() {
    let mut setup = setup(&[(ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)], true);
    let card = open_menu(&mut setup, 700.0, 500.0);
    let rect = setup.rig.shell.popup_rect(setup.rig.shell.open_popups()[0]);
    let rect = rect.expect("a card");
    assert_eq!(
        rect.height, 174.0,
        "four rows of 38 and three gaps of 2, inside 8 px all round"
    );
    assert!(
        rect.width >= 220.0,
        "as wide as its widest label wants, and no narrower than 220: {}",
        rect.width
    );
    assert_eq!(setup.rig.comp.number(card.0, "corner_radius"), 20.0);
    assert_eq!(
        effects_of(&setup.rig, card),
        ["program", "border", "border"],
        "the blur behind the card, then its inner outline and the stroke outside it; no shadow"
    );
    let fade = timed(&setup.rig, card, "opacity");
    assert_eq!(fade.len(), 1, "it fades in once");
    assert_eq!((fade[0].0.clone(), fade[0].1), (vec![1.0], 0.16));

    let picture = rows(&setup.rig, card);
    assert_eq!((picture.0, picture.1), (rect.width as u32, 174));
    // The inset left of the first row is the card's own fill: rgb 48 at 0.8 (`Theme.popupSurface`), premultiplied.
    let fill = pixel(&picture, 4, 87);
    assert!(
        (203..=205).contains(&fill[3]),
        "a translucent fill, not an opaque one: {fill:?}"
    );
    assert_eq!(setup.rig.warnings(), Vec::<String>::new());
}

/// `ShellPopup.qml:97-98,121-129`: the card opens from 0.9 and grows to full size in the time of its fade, and closing only fades
/// it. A menu opened at the pointer grows about its corner at the pointer, the point the toolkit names for it (`DeskMenuAt::Point`
/// reveals from the top left); a card the toolkit names no point for grows about the middle of the edge it hangs from.
#[test]
fn the_card_grows_from_0_9_about_its_corner_while_it_fades_in() {
    let mut setup = setup(&[(ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)], true);
    let card = open_menu(&mut setup, 700.0, 500.0);
    let sets = |setup: &Setup, timed: bool| -> Vec<(Vec<f64>, Option<f64>)> {
        setup
            .rig
            .comp
            .ops()
            .into_iter()
            .filter_map(|op| match op {
                TxOp::Set {
                    node,
                    key,
                    value: MirrorValue::List(list),
                    seconds,
                    ..
                } if node == card.0 && key == "scale" && seconds.is_some() == timed => {
                    Some((list, seconds))
                }
                _ => None,
            })
            .collect()
    };
    assert_eq!(
        sets(&setup, false),
        [(vec![f64::from(0.9_f32), f64::from(0.9_f32), 1.0], None)],
        "it opens at 0.9 (an f32 on the way to the compositor)"
    );
    assert_eq!(
        sets(&setup, true),
        [(vec![1.0, 1.0, 1.0], Some(0.16))],
        "and grows to full size in the fade's time"
    );
    assert_eq!(
        setup.rig.comp.number(card.0, "pivot_x"),
        0.0,
        "the corner at the pointer"
    );
    assert_eq!(
        setup.rig.comp.number(card.0, "pivot_y"),
        0.0,
        "of its top edge"
    );
    let rect = setup.rig.shell.popup_rect(setup.rig.shell.open_popups()[0]);
    assert_eq!(
        rect.expect("a card").y,
        500.0,
        "the corner is at the pointer"
    );
    press_key(&mut setup.rig, card, "Escape");
    assert_eq!(sets(&setup, true).len(), 1, "closing plays no zoom");
    assert_eq!(setup.rig.warnings(), Vec::<String>::new());
}

#[test]
fn the_card_fades_out_over_120_ms_when_it_closes() {
    let mut setup = setup(&[(ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)], true);
    let card = open_menu(&mut setup, 700.0, 500.0);
    press_key(&mut setup.rig, card, "Escape");
    let fades = timed(&setup.rig, card, "opacity");
    assert_eq!(fades.len(), 2, "in, then out");
    assert_eq!((fades[1].0.clone(), fades[1].1), (vec![0.0], 0.12));
}

#[test]
fn another_panel_opening_takes_the_menu_away_and_starts_nothing() {
    let mut setup = setup(&[(ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)], true);
    open_menu(&mut setup, 700.0, 500.0);
    setup.wallpaper.close_menu();
    // The card fades out.
    for _ in 0..16 {
        setup.rig.advance(Duration::from_millis(50));
    }
    assert!(
        setup.rig.shell.open_popups().is_empty(),
        "the menu is put away"
    );
    assert!(setup.launches.started.borrow().is_empty());
    // A press on the bare desktop opens it again.
    open_menu(&mut setup, 300.0, 300.0);
    assert_eq!(setup.rig.warnings(), Vec::<String>::new());
}

/// Advances the rig 16 ms at a time until `done` holds, at most `limit` times; how many steps it took.
fn steps_until(setup: &mut Setup, limit: u32, done: impl Fn(&Setup) -> bool) -> Option<u32> {
    for step in 0..=limit {
        if done(setup) {
            return Some(step);
        }
        setup.rig.advance(Duration::from_millis(16));
    }
    None
}

/// A right click (press and release) on `node` at (`x`, `y`).
fn right_click(setup: &Setup, node: Nid, x: f64, y: f64) {
    setup.rig.comp.pointer(node.0, "press", x, y, 0x111);
    setup.rig.comp.pointer(node.0, "release", x, y, 0x111);
}

#[test]
fn right_clicks_as_fast_as_they_come_open_and_close_the_menu_in_turn() {
    // With motion on, so each card that closes is still fading out when the next click comes.
    let mut setup = setup(&[(ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)], false);
    let desktop = setup.node("bingux-wallpaper desktop DP-1");
    open_menu(&mut setup, 700.0, 500.0);
    for round in 0..6 {
        let catcher = Nid(setup
            .rig
            .comp
            .named("bingux-popups-catcher DP-1")
            .expect("the catcher of the open menu"));
        right_click(&setup, catcher, 900.0, 300.0);
        let closed = steps_until(&mut setup, 2, |s| s.rig.shell.open_popups().is_empty());
        assert!(
            closed.is_some(),
            "round {round}: a right click while the menu is up closes it"
        );
        // The next click comes while the card still fades out: it reaches the desktop, not the empty catcher.
        let at = (600.0 + 20.0 * f64::from(round), 400.0);
        right_click(&setup, desktop, at.0, at.1);
        let opened = steps_until(&mut setup, 2, |s| s.rig.shell.open_popups().len() == 1);
        assert!(
            opened.is_some(),
            "round {round}: the click straight after opens the menu again within two frames"
        );
        let card = setup
            .rig
            .shell
            .popup_rect(setup.rig.shell.open_popups()[0])
            .expect("a card");
        assert_eq!((card.x, card.y), at, "round {round}: at the new pointer");
    }
    assert!(setup.launches.started.borrow().is_empty());
    assert_eq!(setup.rig.warnings(), Vec::<String>::new());
}

#[test]
fn a_second_right_press_before_the_menu_is_up_closes_it() {
    let mut setup = setup(&[(ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)], true);
    let desktop = setup.node("bingux-wallpaper desktop DP-1");
    // The first open makes the root that asks for menus; the toggle is about the ones after it.
    open_menu(&mut setup, 700.0, 500.0);
    setup.wallpaper.close_menu();
    assert!(
        steps_until(&mut setup, 4, |s| s.rig.shell.open_popups().is_empty()).is_some(),
        "the first menu goes"
    );
    right_click(&setup, desktop, 700.0, 500.0);
    right_click(&setup, desktop, 700.0, 500.0);
    for _ in 0..8 {
        setup.rig.advance(Duration::from_millis(50));
    }
    assert!(
        setup.rig.shell.open_popups().is_empty(),
        "two right presses in a row leave the menu closed"
    );
    assert_eq!(setup.rig.warnings(), Vec::<String>::new());
}

#[test]
fn the_arrow_keys_light_the_rows_in_order_and_enter_starts_the_lit_one() {
    let mut setup = setup(&[(ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)], true);
    let card = open_menu(&mut setup, 700.0, 500.0);
    let idle = row_weight(&setup.rig, card, 0);
    assert_eq!(
        row_weight(&setup.rig, card, 1),
        idle,
        "it opens with no row lit"
    );

    press_key(&mut setup.rig, card, "Down");
    assert!(
        row_weight(&setup.rig, card, 0) > idle,
        "Down lights the first row"
    );
    assert_eq!(row_weight(&setup.rig, card, 1), idle);

    press_key(&mut setup.rig, card, "Down");
    assert_eq!(row_weight(&setup.rig, card, 0), idle, "and moves on");
    assert!(row_weight(&setup.rig, card, 1) > idle);

    press_key(&mut setup.rig, card, "Return");
    assert_eq!(
        *setup.launches.started.borrow(),
        vec![vec!["bingux-settings".to_owned()]],
        "Enter starts the lit row: Bingux Settings"
    );
    assert!(
        setup.rig.shell.open_popups().is_empty(),
        "and the menu closes"
    );
}

#[test]
fn up_lights_the_last_row_and_escape_closes_without_starting_anything() {
    let mut setup = setup(&[(ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)], true);
    let card = open_menu(&mut setup, 700.0, 500.0);
    let idle = row_weight(&setup.rig, card, 0);
    press_key(&mut setup.rig, card, "Up");
    assert!(
        row_weight(&setup.rig, card, 3) > idle,
        "Up lights Change Background…"
    );
    assert_eq!(row_weight(&setup.rig, card, 0), idle);

    press_key(&mut setup.rig, card, "Escape");
    assert!(setup.rig.shell.open_popups().is_empty());
    assert!(setup.launches.started.borrow().is_empty());
}

#[test]
fn an_output_that_changes_mode_still_shows_the_picture() {
    let mut setup = setup(&[(ONE, "DP-1", (0.0, 0.0, 1024.0, 768.0), 1.0)], true);
    setup
        .rig
        .comp
        .external_set(ONE, "width", MirrorValue::Double(1920.0));
    setup
        .rig
        .comp
        .external_set(ONE, "height", MirrorValue::Double(1080.0));
    setup.rig.turn();
    setup.rig.advance(Duration::from_millis(40));
    setup.show("/pictures/1.png");
    let sizes: Vec<(u32, u32)> = setup
        .decodes
        .asked
        .borrow()
        .iter()
        .map(|(ticket, _)| ticket.pixels)
        .collect();
    assert_eq!(sizes, [(1920, 1080)], "decoded for the new mode");
    setup.answer();
    // A surface made again is named for the time it is made, because the compositor gives a name just freed its old node.
    let made = |what: &str| {
        (2..8)
            .find_map(|n| {
                setup
                    .rig
                    .comp
                    .named(&format!("bingux-wallpaper b DP-1 ({n}) {what}"))
            })
            .map(Nid)
            .expect("the surface was made again")
    };
    let tile = made("tile 0");
    let held = rows(&setup.rig, tile);
    assert_eq!((held.0, held.1), (1920, 1080));
    assert_eq!(
        pixel(&held, 5, 5),
        [5, 5, 1, 255],
        "the picture is drawn, not clear"
    );
    let layer = made("layer");
    assert_eq!(setup.rig.comp.number(layer.0, "opacity"), 1.0);
    assert_eq!(setup.rig.warnings(), Vec::<String>::new());
}

/// A listener that plays the session manager's bridge, and the lines it has been sent.
struct Bridge {
    listener: UnixListener,
    reader: Option<BufReader<UnixStream>>,
    heard: Vec<String>,
}

impl Bridge {
    fn new(name: &str) -> (Self, Ready) {
        let dir = std::env::temp_dir().join(format!(
            "bingux-wallpaper-ready-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ready.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let ready = Ready::connect(&path, "12", "wallpaper").unwrap();
        (
            Self {
                listener,
                reader: None,
                heard: Vec::new(),
            },
            ready,
        )
    }

    /// Reads lines until `done` holds of everything heard, or fails after 10 s.
    fn hear(&mut self, what: &str, done: impl Fn(&[String]) -> bool) {
        let reader = self.reader.get_or_insert_with(|| {
            let (stream, _) = self.listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            BufReader::new(stream)
        });
        while !done(&self.heard) {
            let mut line = String::new();
            assert!(
                reader.read_line(&mut line).unwrap_or(0) > 0,
                "the bridge was not told {what}: {:?}",
                self.heard
            );
            self.heard.push(line.trim_end().to_owned());
        }
    }

    /// Reads whatever arrives in the next 300 ms.
    fn settle(&mut self) {
        let reader = self.reader.as_mut().expect("something was heard before");
        reader
            .get_ref()
            .set_read_timeout(Some(Duration::from_millis(300)))
            .unwrap();
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(n) if n > 0 => self.heard.push(line.trim_end().to_owned()),
                _ => break,
            }
        }
        reader
            .get_ref()
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
    }

    fn said(&self, output: &str, mapped: bool) -> bool {
        self.heard.iter().any(|line| {
            line.contains(&format!(r#""output":"{output}""#))
                && line.ends_with(&format!(r#""mapped":{mapped}}}"#))
        })
    }

    fn ready(&self) -> usize {
        self.heard
            .iter()
            .filter(|line| line.contains(r#""event":"ready""#))
            .count()
    }
}

#[test]
fn the_session_manager_is_told_each_output_is_ready_when_its_picture_is_shown_and_not_before() {
    let (mut bridge, ready) = Bridge::new("each");
    let mut setup = setup_reporting(
        &[
            (ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0),
            (TWO, "DP-2", (1920.0, 0.0, 1280.0, 720.0), 1.0),
        ],
        false,
        Some(ready),
    );
    bridge.hear("the surfaces", |heard| heard.len() >= 3);
    assert!(
        bridge.heard[0].contains(r#""event":"launched""#)
            && bridge.heard[0].contains(r#""required":["wallpaper"]"#),
        "{:?}",
        bridge.heard
    );
    assert!(bridge.said("DP-1", false) && bridge.said("DP-2", false));

    // The preferences are read and name a picture: it is decoded and fades in over 1.1 s. Until that ends, nothing is ready.
    setup.show("/pictures/1.png");
    setup.answer();
    setup.rig.advance(Duration::from_millis(500));
    bridge.settle();
    assert_eq!(bridge.ready(), 0);
    assert!(!bridge.said("DP-1", true));
    setup.rig.advance(Duration::from_millis(700));
    bridge.hear("the first picture shown", |heard| {
        heard.iter().any(|line| line.contains(r#""event":"ready""#))
    });
    assert!(bridge.said("DP-1", true) && bridge.said("DP-2", true));

    // A change of picture does not take a surface back: the session is not unready for a crossfade.
    let before = bridge.heard.len();
    setup.show("/pictures/2.png");
    setup.answer();
    setup.rig.advance(Duration::from_millis(1200));
    bridge.settle();
    assert_eq!(
        bridge.heard.len(),
        before,
        "nothing more is said: {:?}",
        bridge.heard
    );
    assert_eq!(setup.rig.warnings(), Vec::<String>::new());
}

#[test]
fn with_no_picture_the_outputs_are_ready_as_soon_as_the_preferences_are_read() {
    let (mut bridge, ready) = Bridge::new("none");
    let mut setup = setup_reporting(
        &[(ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)],
        false,
        Some(ready),
    );
    bridge.hear("the surface", |heard| heard.len() >= 2);
    assert!(bridge.said("DP-1", false));
    bridge.settle();
    assert_eq!(bridge.ready(), 0, "the preferences are not read yet");
    setup.wallpaper.resolved(Resolved::None, setup.rig.now);
    setup.rig.turn();
    bridge.hear("ready", |heard| {
        heard.iter().any(|line| line.contains(r#""event":"ready""#))
    });
    assert!(bridge.said("DP-1", true));
}

#[test]
fn a_picture_that_cannot_be_made_does_not_hold_the_session_up() {
    let (mut bridge, ready) = Bridge::new("failed");
    let mut setup = setup_reporting(
        &[(ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)],
        false,
        Some(ready),
    );
    setup.show("/pictures/broken.png");
    let asked: Vec<(Ticket, PathBuf)> = setup.decodes.asked.borrow_mut().drain(..).collect();
    for (ticket, _) in asked {
        setup
            .wallpaper
            .decoded(ticket, Err("not a picture".to_owned()), setup.rig.now);
    }
    setup.rig.turn();
    bridge.hear("ready", |heard| {
        heard.iter().any(|line| line.contains(r#""event":"ready""#))
    });
    assert!(bridge.said("DP-1", true));
}

#[test]
fn reduced_motion_is_ready_as_soon_as_the_picture_is_in_place() {
    let (mut bridge, ready) = Bridge::new("reduced");
    let mut setup = setup_reporting(
        &[(ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)],
        true,
        Some(ready),
    );
    setup.show("/pictures/1.png");
    setup.answer();
    bridge.hear("ready", |heard| {
        heard.iter().any(|line| line.contains(r#""event":"ready""#))
    });
}

#[test]
fn the_menu_is_kept_inside_the_output_s_new_size_after_a_mode_change() {
    let mut setup = setup(&[(ONE, "DP-1", (0.0, 0.0, 1024.0, 768.0), 1.0)], true);
    setup
        .rig
        .comp
        .external_set(ONE, "width", MirrorValue::Double(1920.0));
    setup
        .rig
        .comp
        .external_set(ONE, "height", MirrorValue::Double(1080.0));
    setup.rig.turn();
    setup.rig.advance(Duration::from_millis(40));
    let desktop = setup.node("bingux-wallpaper desktop DP-1");
    setup
        .rig
        .comp
        .pointer(desktop.0, "press", 1900.0, 1070.0, 0x111);
    for _ in 0..8 {
        setup.rig.advance(Duration::from_millis(50));
    }
    let popups = setup.rig.shell.open_popups();
    assert_eq!(popups.len(), 1, "the menu is up");
    let card = setup.rig.shell.popup_rect(popups[0]).expect("a card");
    assert_eq!(card.right(), 1912.0, "8 px from the new right edge");
    assert_eq!(
        card.bottom(),
        968.0,
        "above the dock's room of the new height"
    );
}
