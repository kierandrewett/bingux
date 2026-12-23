//! Contract tests of the capture tool: its cards against Gnoblin's test compositor.
//!
//! They assert what pixels cannot show: that there is one selector card over each output and the toolbar on the first, where each
//! is and what it takes, that the toolbar takes the keyboard, that the close button follows the card as it grows to the settings page
//! and back with the curve and the length the QML has, that a press on the region dims the toolbar, that Escape goes back one level
//! at a time, that a flat renderer plays no motion, and that nothing is written to a picture while the tool is idle.
#[path = "../../../host/tests/support/mod.rs"]
mod support;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use bingux_shell_capture::options::Options;
use bingux_shell_capture::surface::{Carrier, Core, Outside};
use bingux_shell_capture::tool::{TakeRequest, Tool, Window};
use bingux_shell_host::stage::Stage;
use bingux_shell_host::{Anchor, Band, Caps, Nid, OutputInfo, Outputs, Size, SurfaceSpec};
use gnoblin_tree_client::tree_mirror::{MirrorValue, TxOp};
use support::{GPU_KINDS, Rig, SOFTWARE_KINDS};

const ONE: u64 = 30;
const TWO: u64 = 31;

#[derive(Default)]
struct Told {
    panels: Vec<bool>,
    takes: Vec<String>,
    warnings: Vec<String>,
}

struct Listener(Rc<RefCell<Told>>);

impl Outside for Listener {
    fn panel(&self, open: bool) {
        self.0.borrow_mut().panels.push(open);
    }

    fn take(&self, request: &TakeRequest) {
        self.0.borrow_mut().takes.push(request.screen.clone());
    }

    fn warn(&self, text: &str) {
        self.0.borrow_mut().warnings.push(text.to_owned());
    }
}

struct Setup {
    rig: Rig,
    core: Rc<Core>,
    told: Rc<RefCell<Told>>,
}

fn caps(kinds: &[&str]) -> Caps {
    let has = |name: &str| kinds.contains(&name);
    Caps {
        shadow: has("shadow"),
        inset_shadow: has("inset-shadow"),
        border: has("border"),
        background: has("background"),
        program: has("program"),
        reduced_motion: false,
    }
}

fn setup(kinds: &[&str], outputs: &[(u64, &str, (f64, f64, f64, f64), f64)]) -> Setup {
    let mut rig = Rig::with_kinds(outputs, kinds);
    let known: Rc<RefCell<Vec<OutputInfo>>> = Rc::default();
    let mut spec = SurfaceSpec::new(
        "bingux-capture",
        Band::Overlay,
        Anchor {
            top: true,
            left: true,
            ..Anchor::default()
        },
        Size {
            width: 8,
            height: 8,
        },
    );
    spec.input = false;
    spec.draws = false;
    spec.outputs = Outputs::All;
    let carriers = Rc::clone(&known);
    rig.shell.add_surface(
        spec,
        Box::new(move |attach| Box::new(Carrier::new(&carriers, attach))),
    );
    let told: Rc<RefCell<Told>> = Rc::default();
    let kinds: Vec<String> = kinds.iter().map(|kind| (*kind).to_owned()).collect();
    let core = Core::new(
        rig.shell.handle(),
        Tool::new(Options::default()),
        None,
        known,
        Box::new(move || {
            let names: Vec<&str> = kinds.iter().map(String::as_str).collect();
            caps(&names)
        }),
        Box::new(|| {
            vec![Window {
                id: 7,
                x: 100.0,
                y: 100.0,
                width: 400.0,
                height: 300.0,
                title: "A window".to_owned(),
                app_id: "org.example.App".to_owned(),
            }]
        }),
        Box::new(Listener(Rc::clone(&told))),
    );
    rig.start();
    rig.turn();
    Setup { rig, core, told }
}

fn one_output() -> Setup {
    setup(
        &GPU_KINDS,
        &[(ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)],
    )
}

fn two_outputs() -> Setup {
    setup(
        &GPU_KINDS,
        &[
            (ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0),
            (TWO, "DP-2", (1920.0, 0.0, 1280.0, 720.0), 1.0),
        ],
    )
}

/// The nodes of the open cards, in the order they were opened: the selectors, then the toolbar, then the close button.
fn cards(rig: &Rig) -> Vec<Nid> {
    rig.shell
        .open_popups()
        .into_iter()
        .map(|id| rig.shell.popup_node(id).expect("a card has a node"))
        .collect()
}

fn number(rig: &Rig, node: Nid, key: &str) -> f64 {
    match rig.comp.value(node.0, key) {
        Some(MirrorValue::Double(value)) => value,
        other => panic!("{key} of {node:?} is {other:?}"),
    }
}

fn rect(rig: &Rig, node: Nid) -> (f64, f64, f64, f64) {
    (
        number(rig, node, "x"),
        number(rig, node, "y"),
        number(rig, node, "width"),
        number(rig, node, "height"),
    )
}

fn timed(rig: &Rig, node: Nid, key: &str) -> Vec<(f64, f64)> {
    rig.comp
        .ops()
        .into_iter()
        .filter_map(|op| match op {
            TxOp::Set {
                node: n,
                key: k,
                value: MirrorValue::Double(to),
                seconds: Some(seconds),
                ..
            } if n == node.0 && k == key => Some((to, seconds)),
            _ => None,
        })
        .collect()
}

fn tap(rig: &Rig, node: Nid, key: &str) {
    rig.comp.key(node.0, key, "", true);
    rig.comp.key(node.0, key, "", false);
}

fn press(rig: &Rig, node: Nid, x: f64, y: f64) {
    rig.comp.pointer(node.0, "motion", x, y, 0);
    rig.comp.pointer(node.0, "press", x, y, 0x110);
}

fn release(rig: &Rig, node: Nid, x: f64, y: f64) {
    rig.comp.pointer(node.0, "release", x, y, 0x110);
}

#[test]
fn opening_puts_a_selector_over_the_output_and_the_toolbar_on_it_with_the_keyboard() {
    let mut s = one_output();
    assert!(!s.core.is_open());
    s.core.open();
    s.rig.turn();
    assert!(s.core.is_open());
    let nodes = cards(&s.rig);
    assert_eq!(
        nodes.len(),
        3,
        "the selector, the toolbar and its close button"
    );
    let (selector, toolbar, close) = (nodes[0], nodes[1], nodes[2]);
    assert_eq!(rect(&s.rig, selector), (0.0, 0.0, 1920.0, 1080.0));
    assert_eq!(rect(&s.rig, toolbar), (800.0, 880.0, 320.0, 176.0));
    assert_eq!(
        rect(&s.rig, close),
        (1104.0, 864.0, 32.0, 32.0),
        "centred on the toolbar's top right corner"
    );
    assert_eq!(
        s.rig.stage().focus(),
        Some(toolbar),
        "the toolbar has the keyboard"
    );
    assert_eq!(s.told.borrow().panels, [true]);
    assert!(s.rig.warnings().is_empty(), "{:?}", s.rig.warnings());
    s.core.close();
    s.rig.turn();
    assert!(cards(&s.rig).is_empty());
    assert_eq!(s.told.borrow().panels, [true, false]);
}

#[test]
fn every_output_has_a_selector_and_the_toolbar_is_on_the_first() {
    let mut s = two_outputs();
    s.core.open();
    s.rig.turn();
    let nodes = cards(&s.rig);
    assert_eq!(nodes.len(), 4);
    assert_eq!(rect(&s.rig, nodes[0]), (0.0, 0.0, 1920.0, 1080.0));
    assert_eq!(
        rect(&s.rig, nodes[1]),
        (0.0, 0.0, 1280.0, 720.0),
        "a card's place is in its own output's pixels"
    );
    assert_eq!(rect(&s.rig, nodes[2]).0, 800.0, "the toolbar is on DP-1");
}

#[test]
fn a_press_on_another_output_moves_the_toolbar_there() {
    let mut s = two_outputs();
    s.core.open();
    s.rig.turn();
    let second = cards(&s.rig)[1];
    press(&s.rig, second, 100.0, 100.0);
    s.rig.turn();
    release(&s.rig, second, 100.0, 100.0);
    s.rig.advance(Duration::from_millis(400));
    let nodes = cards(&s.rig);
    assert_eq!(
        nodes.len(),
        4,
        "still two selectors, a toolbar and a close button"
    );
    let toolbar = nodes[2];
    assert_eq!(rect(&s.rig, toolbar), (480.0, 520.0, 320.0, 176.0));
    let status: serde_json::Value = serde_json::from_str(&s.core.status()).unwrap();
    assert_eq!(status["screen"], "DP-2");
}

#[test]
fn drawing_on_the_selector_makes_the_region_and_a_held_press_dims_the_toolbar() {
    let mut s = one_output();
    s.core.open();
    s.rig.turn();
    let nodes = cards(&s.rig);
    let (selector, toolbar) = (nodes[0], nodes[1]);
    press(&s.rig, selector, 100.0, 100.0);
    s.rig.turn();
    s.rig.comp.pointer(selector.0, "motion", 400.0, 300.0, 0);
    s.rig.turn();
    let dims = timed(&s.rig, toolbar, "opacity");
    assert!(
        dims.iter()
            .any(|(to, seconds)| *to == 0.25 && (*seconds - 0.1).abs() < 1e-9),
        "the toolbar fades to a quarter over 100 ms: {dims:?}"
    );
    release(&s.rig, selector, 400.0, 300.0);
    s.rig.turn();
    let dims = timed(&s.rig, toolbar, "opacity");
    assert!(
        dims.iter()
            .any(|(to, seconds)| *to == 1.0 && (*seconds - 0.1).abs() < 1e-9),
        "and back: {dims:?}"
    );
    let status: serde_json::Value = serde_json::from_str(&s.core.status()).unwrap();
    assert_eq!(status["region"]["x"], 100.0);
    assert_eq!(status["region"]["width"], 300.0);
    assert_eq!(status["region"]["height"], 200.0);
}

#[test]
fn the_card_grows_to_the_settings_page_over_180_ms_and_the_close_button_follows() {
    let mut s = one_output();
    s.core.open();
    s.rig.turn();
    s.core.set_settings(true);
    for _ in 0..30 {
        s.rig.advance(Duration::from_millis(20));
    }
    let nodes = cards(&s.rig);
    let (toolbar, close) = (nodes[1], nodes[2]);
    let (x, y, width, height) = rect(&s.rig, toolbar);
    assert_eq!(width, 360.0);
    assert!((440.0..=470.0).contains(&height), "{height}");
    assert_eq!(x, 780.0);
    assert!(
        (y + height - (1080.0 - 24.0)).abs() < 0.1,
        "the card ends 24 px above the bottom: {}",
        y + height
    );
    assert_eq!(
        rect(&s.rig, close),
        (x + width - 16.0, y - 16.0, 32.0, 32.0)
    );
    s.core.set_settings(false);
    for _ in 0..30 {
        s.rig.advance(Duration::from_millis(20));
    }
    assert_eq!(rect(&s.rig, toolbar), (800.0, 880.0, 320.0, 176.0));
}

#[test]
fn escape_goes_back_from_the_settings_and_then_closes() {
    let mut s = one_output();
    s.core.open();
    s.rig.turn();
    s.core.set_settings(true);
    s.rig.advance(Duration::from_millis(400));
    let toolbar = cards(&s.rig)[1];
    tap(&s.rig, toolbar, "Escape");
    s.rig.advance(Duration::from_millis(400));
    assert!(s.core.is_open(), "the first Escape leaves the settings");
    assert!(!s.core.tool().options_open());
    let toolbar = cards(&s.rig)[1];
    tap(&s.rig, toolbar, "Escape");
    s.rig.advance(Duration::from_millis(400));
    assert!(!s.core.is_open());
    assert!(cards(&s.rig).is_empty());
}

#[test]
fn the_shortcut_toggles_and_return_takes_nothing_while_the_recorder_is_not_ready() {
    let mut s = one_output();
    s.core.shortcut();
    s.rig.turn();
    assert!(s.core.is_open());
    let toolbar = cards(&s.rig)[1];
    tap(&s.rig, toolbar, "Return");
    s.rig.turn();
    assert!(s.core.is_open(), "Return takes nothing: the shutter is off");
    assert!(s.told.borrow().takes.is_empty());
    s.core.shortcut();
    s.rig.turn();
    assert!(!s.core.is_open());
}

#[test]
fn the_arrows_nudge_the_region_and_the_window_target_chooses_with_tab() {
    let mut s = one_output();
    s.core.open();
    s.rig.turn();
    let toolbar = cards(&s.rig)[1];
    tap(&s.rig, toolbar, "Right");
    s.rig.turn();
    let status: serde_json::Value = serde_json::from_str(&s.core.status()).unwrap();
    assert_eq!(status["region"]["x"], 385.0);
    s.core.set_option("target", "window");
    s.rig.turn();
    tap(&s.rig, toolbar, "Tab");
    s.rig.turn();
    let status: serde_json::Value = serde_json::from_str(&s.core.status()).unwrap();
    assert_eq!(status["window"], 7, "Tab chose the window");
}

#[test]
fn a_flat_renderer_plays_no_motion() {
    let mut s = setup(
        &SOFTWARE_KINDS,
        &[(ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)],
    );
    s.core.open();
    s.rig.turn();
    let toolbar = cards(&s.rig)[1];
    s.core.set_settings(true);
    s.rig.advance(Duration::from_millis(20));
    assert!(
        timed(&s.rig, toolbar, "opacity")
            .iter()
            .all(|(_, seconds)| *seconds == 0.0),
        "no fade"
    );
    let (_, _, width, _) = rect(&s.rig, toolbar);
    assert_eq!(
        width, 360.0,
        "the card is at its size in the turn that asked"
    );
}

#[test]
fn an_idle_selector_writes_no_pixels() {
    // What paints after the first frame is the work that was not ready for it: the toolbar's icons are rasterised on a worker thread
    // and each batch that comes back repaints it, so the pictures land in real time, a few turns after the card opened. The test lets
    // them land (a turn each 10 ms of real time, until 40 turns in a row write nothing) and holds that, once they have, the
    // tool writes nothing for as long as it is left alone.
    let mut s = one_output();
    s.core.open();
    let mut history: Vec<Vec<usize>> = Vec::new();
    let mut quiet = 0;
    for _ in 0..400 {
        std::thread::sleep(Duration::from_millis(10));
        s.rig.advance(Duration::from_millis(50));
        let nodes = cards(&s.rig);
        let now: Vec<usize> = nodes
            .iter()
            .map(|n| s.rig.stage().picture_writes(*n))
            .collect();
        quiet = if history.last() == Some(&now) {
            quiet + 1
        } else {
            0
        };
        history.push(now);
        if quiet >= 40 {
            break;
        }
    }
    assert!(
        quiet >= 40,
        "the pictures never settled: {:?}",
        history.last()
    );
    let settled = history.last().cloned().expect("a turn was taken");
    assert!(
        settled.iter().all(|writes| *writes > 0),
        "every card was written: {settled:?}"
    );
    // The selector (a shade) and the close button are one picture each; the toolbar's extra pictures are its icons' and nothing more.
    assert_eq!(settled[0], 1, "the selector is written once");
    assert!(
        settled[1] <= 4,
        "the toolbar: its first frame and its icons' batches: {settled:?}"
    );
    for _ in 0..5 {
        s.rig.advance(Duration::from_millis(200));
    }
    let nodes = cards(&s.rig);
    let after: Vec<usize> = nodes
        .iter()
        .map(|n| s.rig.stage().picture_writes(*n))
        .collect();
    assert_eq!(settled, after, "idle: nothing is written");
}

#[test]
fn the_carrier_is_one_transparent_pixel() {
    let mut s = one_output();
    let carrier = s.rig.node("bingux-capture DP-1");
    assert!(s.rig.stage().picture_writes(carrier) <= 1);
}
