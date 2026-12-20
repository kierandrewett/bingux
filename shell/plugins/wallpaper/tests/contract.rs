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
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use bingux_shell_host::Nid;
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
}

fn env(reduced: bool) -> Env {
    Env {
        continuing: false,
        reduced_motion: reduced,
        settings: "bingux-settings".to_owned(),
    }
}

fn setup(outputs: &[(u64, &str, (f64, f64, f64, f64), f64)], reduced: bool) -> Setup {
    let mut rig = Rig::new(outputs);
    let decodes = Rc::new(Decodes::default());
    let wallpaper = Wallpaper::new(&env(reduced), decodes.clone(), Rc::new(Launches::default()));
    wallpaper.install(&mut rig.shell);
    rig.start();
    rig.turn();
    Setup {
        rig,
        wallpaper,
        decodes,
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
            .find_map(|n| setup.rig.comp.named(&format!("bingux-wallpaper b DP-1 ({n}) {what}")))
            .map(Nid)
            .expect("the surface was made again")
    };
    let tile = made("tile 0");
    let held = rows(&setup.rig, tile);
    assert_eq!((held.0, held.1), (1920, 1080));
    assert_eq!(pixel(&held, 5, 5), [5, 5, 1, 255], "the picture is drawn, not clear");
    let layer = made("layer");
    assert_eq!(setup.rig.comp.number(layer.0, "opacity"), 1.0);
    assert_eq!(setup.rig.warnings(), Vec::<String>::new());
}
