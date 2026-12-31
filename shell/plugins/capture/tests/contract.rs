//! Contract tests of the capture tool: its cards against Gnoblin's test compositor.
//!
//! They assert what pixels cannot show: that there is one selector card over each output and the toolbar on the first, where each
//! is and what it takes, that the toolbar takes the keyboard, that the close button follows the card as it grows to the settings page
//! and back with the curve and the length the QML has, that a press on the region dims the toolbar, that Escape goes back one level
//! at a time, that a flat renderer plays no motion, and that nothing is written to a picture while the tool is idle. The worker is a
//! script here: what the tool asks of it and how it follows what the worker says (`design/surfaces/capture.md`, "The worker") are
//! checked without a program or a screen.
#[path = "../../../host/tests/support/mod.rs"]
mod support;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use bingux_shell_capture::options::Options;
use bingux_shell_capture::store::Store;
use bingux_shell_capture::surface::{BUSY, Core, NO_CHANGE, NO_WINDOW, Outside};
use bingux_shell_capture::tool::{TakeRequest, Tool, Window};
use bingux_shell_capture::worker::{Event, Found, Frozen, Job, Worker};
use bingux_shell_host::stage::Stage;
use bingux_shell_host::{Caps, Chores, Modifiers, Nid, OutputInfo};
use gnoblin_tree_client::tree_mirror::{MirrorValue, TxOp};
use support::{GPU_KINDS, Rig, SOFTWARE_KINDS};

const ONE: u64 = 30;
const TWO: u64 = 31;

#[derive(Default)]
struct Told {
    panels: Vec<bool>,
    takes: Vec<String>,
    warnings: Vec<String>,
    phases: Vec<serde_json::Value>,
}

/// A preview that answers when the test says so.
type Late = Box<dyn FnOnce(Frozen)>;

/// The answer of the folder chooser.
type FolderAnswer = Box<dyn FnOnce(Result<Option<String>, String>)>;

/// What the scripted worker is told and what it answers.
#[derive(Default)]
struct Script {
    found: Found,
    frozen: Frozen,
    /// The preview answers when the test says so, not at once.
    defer_preview: bool,
    pending: Option<Late>,
    started: Vec<serde_json::Value>,
    stops: Vec<Option<f64>>,
    heard: Option<Rc<dyn Fn(Event)>>,
    folder: Option<Result<Option<String>, String>>,
    previews: usize,
    /// The folder chooser answers when the test says so, not at once.
    defer_folder: bool,
    folder_pending: Option<FolderAnswer>,
    /// The answers a newer request replaced: the choosers that are still up of selectors that were closed.
    folder_older: Vec<FolderAnswer>,
    folders: usize,
}

struct Scripted(Rc<RefCell<Script>>);

struct Running(Rc<RefCell<Script>>);

impl Job for Running {
    fn stop(&self, hovered_at: Option<f64>) {
        self.0.borrow_mut().stops.push(hovered_at);
    }
}

impl Worker for Scripted {
    fn capabilities(&self, done: Box<dyn FnOnce(Found)>) {
        let found = self.0.borrow().found.clone();
        done(found);
    }

    fn preview(&self, _: &[bingux_shell_capture::tool::Screen], done: Box<dyn FnOnce(Frozen)>) {
        let mut script = self.0.borrow_mut();
        script.previews += 1;
        if script.defer_preview {
            script.pending = Some(done);
        } else {
            let frozen = script.frozen.clone();
            drop(script);
            done(frozen);
        }
    }

    fn start(&self, request: &str, heard: Box<dyn Fn(Event)>) -> Result<Box<dyn Job>, String> {
        let mut script = self.0.borrow_mut();
        script
            .started
            .push(serde_json::from_str(request).expect("the request is JSON"));
        script.heard = Some(Rc::from(heard));
        Ok(Box::new(Running(Rc::clone(&self.0))))
    }

    fn choose_folder(&self, done: Box<dyn FnOnce(Result<Option<String>, String>)>) {
        let mut script = self.0.borrow_mut();
        script.folders += 1;
        if script.defer_folder {
            if let Some(older) = script.folder_pending.replace(done) {
                script.folder_older.push(older);
            }
            return;
        }
        let answer = script.folder.take().unwrap_or(Ok(None));
        drop(script);
        done(answer);
    }
}

fn ready() -> Found {
    Found {
        ready: true,
        window: true,
        audio: true,
        clean_stop: true,
        reason: String::new(),
    }
}

struct Listener(Rc<RefCell<Told>>);

impl Outside for Listener {
    fn panel(&self, open: bool) {
        self.0.borrow_mut().panels.push(open);
    }

    fn take(&self, request: &TakeRequest) {
        self.0.borrow_mut().takes.push(request.screen.clone());
    }

    fn phase(&self, status: &str) {
        self.0
            .borrow_mut()
            .phases
            .push(serde_json::from_str(status).expect("the status is JSON"));
    }

    fn warn(&self, text: &str) {
        self.0.borrow_mut().warnings.push(text.to_owned());
    }
}

struct Setup {
    rig: Rig,
    core: Rc<Core>,
    told: Rc<RefCell<Told>>,
    script: Rc<RefCell<Script>>,
    /// The outputs the tool is told of, which a test may change, and how many times it was asked for them.
    outputs: Rc<RefCell<Vec<OutputInfo>>>,
    reads: Rc<Cell<usize>>,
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

/// An output: its id, name, rectangle and scale.
type Spec<'a> = (u64, &'a str, (f64, f64, f64, f64), f64);

fn setup(kinds: &[&str], outputs: &[Spec<'_>]) -> Setup {
    setup_with(kinds, outputs, None)
}

/// `setup`, with the preferences kept in `store`.
fn setup_with(kinds: &[&str], outputs: &[Spec<'_>], store: Option<Store>) -> Setup {
    let mut rig = Rig::with_kinds(outputs, kinds);
    let known = Rc::new(RefCell::new(rig.stage().outputs().expect("the outputs")));
    let reads: Rc<Cell<usize>> = Rc::default();
    let told: Rc<RefCell<Told>> = Rc::default();
    let script: Rc<RefCell<Script>> = Rc::default();
    script.borrow_mut().found = ready();
    let kinds: Vec<String> = kinds.iter().map(|kind| (*kind).to_owned()).collect();
    let core = Core::new(
        rig.shell.handle(),
        Tool::new(Options::default()),
        store,
        Box::new({
            let (known, reads) = (Rc::clone(&known), Rc::clone(&reads));
            move || {
                reads.set(reads.get() + 1);
                known.borrow().clone()
            }
        }),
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
                toplevel_id: "gnoblin-0000000000000007".to_owned(),
            }]
        }),
        Box::new(Listener(Rc::clone(&told))),
        Box::new(Scripted(Rc::clone(&script))),
        Some("/usr/libexec/bingux/bingux-image-clipboard".to_owned()),
        Chores::inline(),
    );
    // What the first opening would learn: the recorder is there.
    core.refresh_capabilities();
    rig.start();
    rig.turn();
    Setup {
        rig,
        core,
        told,
        script,
        outputs: known,
        reads,
    }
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

/// Where the compositor puts a card on one axis: the card's own coordinate.
fn place(rig: &Rig, node: Nid, key: &str) -> f64 {
    number(rig, node, key)
}

fn rect(rig: &Rig, node: Nid) -> (f64, f64, f64, f64) {
    (
        place(rig, node, "x"),
        place(rig, node, "y"),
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
fn tab_past_the_toolbars_last_button_reaches_the_close_button_and_tab_from_it_comes_back() {
    // The QML's close button is one more Tab stop of the toolbar's window.
    let mut s = one_output();
    s.core.open();
    s.rig.turn();
    let nodes = cards(&s.rig);
    let (toolbar, close) = (nodes[1], nodes[2]);
    assert_eq!(s.rig.stage().focus(), Some(toolbar));
    let mut reached = false;
    for _ in 0..40 {
        tap(&s.rig, toolbar, "Tab");
        s.rig.advance(Duration::from_millis(40));
        if s.rig.stage().focus() == Some(close) {
            reached = true;
            break;
        }
    }
    assert!(
        reached,
        "Tab walked off the last button onto the close card"
    );
    tap(&s.rig, close, "Tab");
    s.rig.advance(Duration::from_millis(40));
    assert_eq!(
        s.rig.stage().focus(),
        Some(toolbar),
        "Tab from the close card goes back to the toolbar"
    );
    tap(&s.rig, toolbar, "Tab");
    s.rig.advance(Duration::from_millis(40));
    assert!(s.rig.warnings().is_empty(), "{:?}", s.rig.warnings());
}

#[test]
fn each_selector_is_drawn_at_the_scale_of_its_own_output() {
    // Two outputs at fractional scales that differ: a picture has the pixels of its output, not of the other's.
    let mut s = setup(
        &GPU_KINDS,
        &[
            (ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.25),
            (TWO, "DP-2", (1920.0, 0.0, 1280.0, 720.0), 1.5),
        ],
    );
    s.core.open();
    for _ in 0..10 {
        s.rig.advance(Duration::from_millis(40));
    }
    let nodes = cards(&s.rig);
    let mut seen = Vec::new();
    for node in nodes {
        let logical = number(&s.rig, node, "width");
        let height = number(&s.rig, node, "height");
        let (scale, name) = if logical == 1920.0 {
            (1.25, "DP-1")
        } else if logical == 1280.0 {
            (1.5, "DP-2")
        } else {
            continue;
        };
        let picture = s
            .rig
            .stage()
            .picture(node)
            .unwrap_or_else(|| panic!("the selector of {name} was drawn"));
        assert_eq!(
            (f64::from(picture.width), f64::from(picture.height)),
            ((logical * scale).round(), (height * scale).round()),
            "the selector of {name} has the pixels of its own scale {scale}"
        );
        seen.push(name);
    }
    assert_eq!(seen.len(), 2, "a selector on each output: {seen:?}");
    assert!(s.rig.warnings().is_empty(), "{:?}", s.rig.warnings());
}

#[test]
fn escape_on_the_close_card_goes_back_from_the_settings_page_and_closes_from_the_toolbar() {
    // `CaptureTool.qml:214-219,705` `backOrClose`: the same handler whichever button has the keyboard.
    let mut s = one_output();
    assert_eq!(s.core.open_options(), Ok(()));
    for _ in 0..30 {
        s.rig.advance(Duration::from_millis(20));
    }
    assert_eq!(status(&s)["optionsOpen"], true);
    let nodes = cards(&s.rig);
    let (toolbar, close) = (nodes[1], nodes[2]);
    let mut reached = false;
    for _ in 0..60 {
        tap(&s.rig, toolbar, "Tab");
        s.rig.advance(Duration::from_millis(40));
        if s.rig.stage().focus() == Some(close) {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab walked onto the close card");
    tap(&s.rig, close, "Escape");
    s.rig.advance(Duration::from_millis(40));
    assert!(s.core.is_open(), "Escape on the card left the tool open");
    assert_eq!(
        status(&s)["optionsOpen"],
        false,
        "and went back from the settings page to the toolbar"
    );
    tap(&s.rig, close, "Escape");
    s.rig.advance(Duration::from_millis(40));
    assert!(!s.core.is_open(), "Escape on the toolbar's page closes it");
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
    assert!((380.0..=410.0).contains(&height), "{height}");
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

/// A frozen picture of `DP-1` that is two real files.
fn frozen(name: &str) -> (Frozen, Vec<std::path::PathBuf>) {
    let dir = std::env::temp_dir().join(format!(
        "bingux-capture-contract-{name}-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("a folder");
    let plain = dir.join("t-0-plain.png");
    let cursor = dir.join("t-0-cursor.png");
    std::fs::write(&plain, b"p").expect("a file");
    std::fs::write(&cursor, b"c").expect("a file");
    let mut images = std::collections::BTreeMap::new();
    images.insert("DP-1".to_owned(), (plain.clone(), cursor.clone()));
    (
        Frozen {
            token: "t".to_owned(),
            images,
            warning: String::new(),
        },
        vec![plain, cursor],
    )
}

fn status(s: &Setup) -> serde_json::Value {
    serde_json::from_str(&s.core.status()).expect("the status is JSON")
}

#[test]
fn the_shortcut_toggles_the_selector() {
    let mut s = one_output();
    s.core.shortcut();
    s.rig.turn();
    assert!(s.core.is_open());
    s.core.shortcut();
    s.rig.turn();
    assert!(!s.core.is_open());
}

#[test]
fn the_selector_opens_over_the_frozen_picture_and_says_nothing_of_it() {
    let mut s = one_output();
    let (frozen, files) = frozen("open");
    s.script.borrow_mut().frozen = frozen;
    s.core.open();
    s.rig.turn();
    let state = status(&s);
    assert_eq!(state["picture"], true);
    assert_eq!(
        state["message"], "",
        "no line at the top when the picture is frozen"
    );
    assert!(
        files.iter().all(|file| file.exists()),
        "the pictures are kept while the selector is up"
    );
    s.core.close();
    assert!(
        files.iter().all(|file| !file.exists()),
        "and removed when it closes"
    );
    let _ = std::fs::remove_dir_all(files[0].parent().unwrap());
}

#[test]
fn a_worker_that_cannot_capture_leaves_the_live_desktop_with_the_reason_and_the_shutter_off() {
    let mut s = one_output();
    s.script.borrow_mut().found = Found {
        reason: "The compositor does not offer wl_shm, so it cannot capture the screen".to_owned(),
        ..Found::default()
    };
    s.core.refresh_capabilities();
    s.core.open();
    s.rig.turn();
    let state = status(&s);
    assert_eq!(state["state"], "selecting");
    assert_eq!(state["ready"], false);
    assert_eq!(state["picture"], false);
    assert_eq!(
        state["message"],
        "Live preview · The compositor does not offer wl_shm, so it cannot capture the screen"
    );
    let toolbar = cards(&s.rig)[1];
    tap(&s.rig, toolbar, "Return");
    s.rig.turn();
    assert!(s.core.is_open(), "Return takes nothing: the shutter is off");
    assert!(s.script.borrow().started.is_empty());
}

#[test]
fn a_selector_closed_while_the_picture_is_taken_never_opens_and_its_files_go() {
    let mut s = one_output();
    let (frozen, files) = frozen("late");
    s.script.borrow_mut().defer_preview = true;
    s.core.shortcut();
    s.rig.turn();
    assert!(!s.core.is_open(), "the selector waits for the picture");
    assert_eq!(status(&s)["state"], "preparing");
    s.core.shortcut();
    assert_eq!(
        status(&s)["state"],
        "idle",
        "the shortcut closes a selector that is being prepared"
    );
    let late = s
        .script
        .borrow_mut()
        .pending
        .take()
        .expect("a preview was asked for");
    late(frozen);
    s.rig.turn();
    assert!(!s.core.is_open());
    assert!(
        files.iter().all(|file| !file.exists()),
        "a picture nobody wants is removed"
    );
    let _ = std::fs::remove_dir_all(files[0].parent().unwrap());
}

#[test]
fn return_asks_the_worker_for_the_region_and_the_selector_goes() {
    let mut s = one_output();
    let (frozen, files) = frozen("take");
    s.script.borrow_mut().frozen = frozen;
    s.core.open();
    s.rig.turn();
    s.core.set_option("copy", "true");
    let toolbar = cards(&s.rig)[1];
    tap(&s.rig, toolbar, "Return");
    s.rig.turn();
    assert!(!s.core.is_open());
    assert!(cards(&s.rig).is_empty());
    assert_eq!(s.told.borrow().takes, ["DP-1"]);
    assert_eq!(s.told.borrow().panels, [true, false]);
    let script = s.script.borrow();
    assert_eq!(script.started.len(), 1);
    let body = &script.started[0];
    assert_eq!(body["kind"], "screenshot");
    assert_eq!(body["target"], "region");
    assert_eq!(body["screen"], "DP-1");
    assert_eq!(
        body["region"],
        serde_json::json!({"x": 384.0, "y": 216.0, "width": 1152.0, "height": 540.0})
    );
    assert_eq!(body["screens"][0]["name"], "DP-1");
    assert_eq!(body["frozen"]["token"], "t");
    assert_eq!(
        body["frozen"]["images"]["DP-1"]["plain"],
        files[0].to_string_lossy().as_ref()
    );
    assert_eq!(body["copy"], true);
    assert_eq!(body["format"], "png");
    assert_eq!(body["maxHeight"], 1080);
    assert_eq!(
        body["clipboard"],
        "/usr/libexec/bingux/bingux-image-clipboard"
    );
    drop(script);
    assert_eq!(status(&s)["state"], "countdown");
    assert!(
        files.iter().all(|file| file.exists()),
        "the worker reads the pictures until it ends"
    );
    let heard = s
        .script
        .borrow()
        .heard
        .clone()
        .expect("the worker was started");
    heard(Event::Saved {
        path: "/home/ada/Pictures/Screenshots/a.png".to_owned(),
        copied: true,
        kind: "screenshot".to_owned(),
        notified: true,
    });
    let state = status(&s);
    assert_eq!(state["state"], "saved");
    assert_eq!(state["saved"], "/home/ada/Pictures/Screenshots/a.png");
    assert_eq!(state["result"], "Screenshot saved · Copied to clipboard");
    assert!(
        files.iter().all(|file| !file.exists()),
        "the pictures go with the capture"
    );
    let _ = std::fs::remove_dir_all(files[0].parent().unwrap());
}

#[test]
fn a_recording_follows_the_workers_phases_and_the_shortcut_stops_it() {
    let mut s = one_output();
    s.core.set_option("kind", "recording");
    s.core.open();
    s.rig.turn();
    let toolbar = cards(&s.rig)[1];
    tap(&s.rig, toolbar, "Return");
    s.rig.turn();
    assert_eq!(s.script.borrow().started[0]["kind"], "recording");
    let heard = s
        .script
        .borrow()
        .heard
        .clone()
        .expect("the worker was started");
    heard(Event::Countdown(3));
    assert_eq!(status(&s)["state"], "countdown");
    assert_eq!(status(&s)["countdown"], 3);
    s.core.shortcut();
    assert_eq!(
        s.script.borrow().stops,
        [None],
        "the shortcut during the countdown cancels"
    );
    heard(Event::Starting);
    assert_eq!(status(&s)["state"], "starting");
    heard(Event::Recording {
        started: 1700.0,
        target: "region".to_owned(),
        region: Some(bingux_shell_capture::region::Region::new(
            10.0, 20.0, 300.0, 200.0,
        )),
    });
    let state = status(&s);
    assert_eq!(state["state"], "recording");
    assert_eq!(state["started"], 1700.0);
    assert_eq!(state["recordingRegion"]["width"], 300.0);
    assert_eq!(
        state["cleanStop"], true,
        "the bar is told the worker can cut a recording at the pointer's hover"
    );
    assert_eq!(
        s.told.borrow().phases.last().unwrap()["cleanStop"],
        true,
        "and so is the event it listens to"
    );
    s.core.shortcut();
    assert_eq!(
        s.script.borrow().stops.len(),
        2,
        "the shortcut stops a recording"
    );
    s.core.stop(Some(1750.0));
    assert_eq!(
        s.script.borrow().stops[2],
        Some(1750.0),
        "a stop from the bar says when the pointer came onto it"
    );
    s.rig.turn();
    let guides = cards(&s.rig);
    assert_eq!(
        guides.len(),
        1,
        "a guide card over the output while a region is recorded"
    );
    assert_eq!(rect(&s.rig, guides[0]), (0.0, 0.0, 1920.0, 1080.0));
    heard(Event::Finalizing);
    assert_eq!(status(&s)["state"], "finalizing");
    s.rig.turn();
    assert!(
        cards(&s.rig).is_empty(),
        "the guide goes when the recording is being written out"
    );
    heard(Event::Saved {
        path: "/v/r.mp4".to_owned(),
        copied: false,
        kind: "recording".to_owned(),
        notified: true,
    });
    assert_eq!(status(&s)["state"], "saved");
    assert_eq!(status(&s)["result"], "Recording saved");
    let phases: Vec<String> = s
        .told
        .borrow()
        .phases
        .iter()
        .map(|status| status["state"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        phases,
        [
            "countdown",
            "countdown",
            "starting",
            "recording",
            "finalizing",
            "saved"
        ],
        "the bar is told of each phase"
    );
}

#[test]
fn a_failed_capture_says_why_and_a_cancelled_one_is_idle() {
    let mut s = one_output();
    s.core.open();
    s.rig.turn();
    let toolbar = cards(&s.rig)[1];
    tap(&s.rig, toolbar, "Return");
    s.rig.turn();
    let heard = s
        .script
        .borrow()
        .heard
        .clone()
        .expect("the worker was started");
    heard(Event::Error {
        message: "No working H.264 encoder".to_owned(),
        partial: "/v/p.mp4".to_owned(),
    });
    let state = status(&s);
    assert_eq!(state["state"], "error");
    assert_eq!(state["result"], "No working H.264 encoder");
    assert_eq!(state["saved"], "/v/p.mp4", "a partial recording is named");
    s.core.shortcut();
    s.rig.turn();
    assert!(s.core.is_open(), "the shortcut opens the selector again");
    s.core.close();
    s.core.open();
    s.rig.turn();
    tap(&s.rig, cards(&s.rig)[1], "Return");
    s.rig.turn();
    let heard = s
        .script
        .borrow()
        .heard
        .clone()
        .expect("the worker was started");
    heard(Event::Cancelled);
    assert_eq!(status(&s)["state"], "idle");
}

#[test]
fn there_is_no_desktop_portal_choice_and_the_shutter_takes() {
    let mut s = one_output();
    // The QML's `backend` preference has no route behind it here, so it is not a preference: a request for it is refused and left
    // out of what the tool reports, and nothing makes the shutter refuse.
    s.core.set_option("backend", "portal");
    assert_eq!(
        s.told.borrow().warnings,
        ["capture: Unknown capture option: backend"]
    );
    let options: serde_json::Value = serde_json::from_str(&s.core.options_json()).unwrap();
    assert!(options.get("backend").is_none());
    assert_eq!(options.as_object().unwrap().len(), 12);
    s.core.open();
    s.rig.turn();
    let toolbar = cards(&s.rig)[1];
    tap(&s.rig, toolbar, "Return");
    s.rig.turn();
    assert_eq!(s.script.borrow().started.len(), 1);
}

#[test]
fn the_chosen_folder_is_kept_and_a_chooser_that_fails_says_so() {
    let mut s = one_output();
    s.core.open();
    s.rig.turn();
    s.script.borrow_mut().folder = Some(Ok(Some("/home/ada/Clips".to_owned())));
    s.core.choose_folder();
    assert_eq!(s.core.tool().options.directory, "/home/ada/Clips");
    s.script.borrow_mut().folder = Some(Err("The file chooser could not be opened".to_owned()));
    s.core.choose_folder();
    assert_eq!(
        status(&s)["message"],
        "The file chooser could not be opened"
    );
    s.script.borrow_mut().folder = Some(Ok(None));
    s.core.choose_folder();
    assert_eq!(
        s.core.tool().options.directory,
        "/home/ada/Clips",
        "a cancelled chooser changes nothing"
    );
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
    // The card takes its new size with the picture drawn for it, which a turn that has other pictures to draw leaves to the next.
    assert!(
        s.rig
            .until(Duration::from_secs(5), |rig| rect(rig, toolbar).2 == 360.0),
        "the card reaches its size"
    );
    assert!(
        timed(&s.rig, toolbar, "opacity")
            .iter()
            .all(|(_, seconds)| *seconds == 0.0),
        "no fade"
    );
    assert!(
        s.rig
            .comp
            .ops()
            .into_iter()
            .filter_map(|op| match op {
                TxOp::Set {
                    node,
                    key,
                    value: MirrorValue::Double(to),
                    seconds,
                    ..
                } if node == toolbar.0 && key == "width" => Some((to, seconds)),
                _ => None,
            })
            .all(|(to, seconds)| [320.0, 360.0].contains(&to) && seconds.is_none_or(|s| s == 0.0)),
        "no size between the two, and none animated"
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

fn answer(text: &str) -> serde_json::Value {
    serde_json::from_str(text).expect("the answer is JSON")
}

#[test]
fn an_interactive_request_opens_the_selector_takes_a_private_png_and_answers_with_its_path() {
    let mut s = one_output();
    s.core.set_option("kind", "recording");
    s.core.set_option("copy", "true");
    assert_eq!(
        answer(&s.core.request_interactive("bad id!")),
        serde_json::json!({"ok": false, "error": "Invalid request ID"})
    );
    assert_eq!(
        answer(&s.core.request_interactive("r1")),
        serde_json::json!({"ok": true})
    );
    s.rig.turn();
    assert!(s.core.is_open());
    assert_eq!(
        s.core.tool().kind().name(),
        "screenshot",
        "a request is a screenshot whatever the preferences say"
    );
    assert_eq!(
        s.core.tool().options.kind.name(),
        "recording",
        "and the preferences are left as they are"
    );
    assert_eq!(answer(&s.core.request_result("r1"))["state"], "pending");
    assert_eq!(
        answer(&s.core.request_interactive("r1")),
        serde_json::json!({"ok": false, "error": "Request ID already used"})
    );
    assert_eq!(
        answer(&s.core.request_interactive("r2")),
        serde_json::json!({"ok": false, "error": "A capture is already in progress"})
    );
    assert_eq!(
        answer(&s.core.press_shutter()),
        serde_json::json!({"ok": true})
    );
    s.rig.turn();
    let body = s.script.borrow().started[0].clone();
    assert_eq!(body["portal"], true);
    assert_eq!(body["kind"], "screenshot");
    assert_eq!(body["copy"], false);
    assert_eq!(body["format"], "png");
    let heard = s
        .script
        .borrow()
        .heard
        .clone()
        .expect("the worker was started");
    heard(Event::Saved {
        path: "/tmp/bingux-screenshot-1a2b3c.png".to_owned(),
        copied: false,
        kind: "screenshot".to_owned(),
        notified: false,
    });
    let result = answer(&s.core.request_result("r1"));
    assert_eq!(result["state"], "saved");
    assert_eq!(result["path"], "/tmp/bingux-screenshot-1a2b3c.png");
    assert_eq!(
        s.core.tool().kind().name(),
        "recording",
        "the preferences show again when the request is over"
    );
    assert_eq!(answer(&s.core.request_result("nope"))["state"], "unknown");
}

#[test]
fn a_request_that_is_cancelled_or_whose_selector_is_closed_is_cancelled() {
    let mut s = one_output();
    assert_eq!(
        answer(&s.core.request_cancel("none")),
        serde_json::json!({"ok": false, "error": "Request is not pending"})
    );
    s.core.request_interactive("c1");
    s.rig.turn();
    assert_eq!(
        answer(&s.core.request_cancel("c1")),
        serde_json::json!({"ok": true})
    );
    assert_eq!(answer(&s.core.request_result("c1"))["state"], "cancelled");
    assert!(!s.core.is_open());
}

#[test]
fn a_desktop_request_starts_the_worker_at_once_with_every_output_and_no_selector() {
    let mut s = two_outputs();
    assert_eq!(
        answer(&s.core.request_desktop("d1")),
        serde_json::json!({"ok": true})
    );
    s.rig.turn();
    assert!(!s.core.is_open());
    let body = s.script.borrow().started[0].clone();
    assert_eq!(body["target"], "screen");
    assert_eq!(body["screen"], "");
    assert_eq!(body["screens"].as_array().unwrap().len(), 2);
    assert_eq!(body["portal"], true);
    let heard = s
        .script
        .borrow()
        .heard
        .clone()
        .expect("the worker was started");
    heard(Event::Error {
        message: "Screenshot needs a compositor that can capture".to_owned(),
        partial: String::new(),
    });
    let result = answer(&s.core.request_result("d1"));
    assert_eq!(result["state"], "error");
    assert_eq!(
        result["message"],
        "Screenshot needs a compositor that can capture"
    );
}

#[test]
fn a_window_capture_names_the_window_by_its_toplevel_identifier() {
    let mut s = one_output();
    s.core.set_option("target", "window");
    s.core.open();
    s.rig.turn();
    let toolbar = cards(&s.rig)[1];
    tap(&s.rig, toolbar, "Tab");
    s.rig.turn();
    tap(&s.rig, toolbar, "Return");
    s.rig.turn();
    let body = s.script.borrow().started[0].clone();
    assert_eq!(body["target"], "window");
    assert_eq!(body["window"], "gnoblin-0000000000000007");
}

#[test]
fn a_click_on_a_window_takes_the_capture_and_a_click_on_no_window_does_not() {
    let mut s = one_output();
    s.core.set_option("target", "window");
    s.core.open();
    s.rig.turn();
    let selector = cards(&s.rig)[0];
    // The window of the list is at 100, 100 and 400 by 300: this is beside it.
    press(&s.rig, selector, 1500.0, 900.0);
    release(&s.rig, selector, 1500.0, 900.0);
    s.rig.turn();
    assert!(s.core.is_open(), "a click on no window takes nothing");
    assert!(s.script.borrow().started.is_empty());
    press(&s.rig, selector, 150.0, 150.0);
    s.rig.turn();
    assert!(
        s.script.borrow().started.is_empty(),
        "the press alone does not"
    );
    release(&s.rig, selector, 150.0, 150.0);
    s.rig.turn();
    assert!(!s.core.is_open(), "the selector goes with the capture");
    let body = s.script.borrow().started[0].clone();
    assert_eq!(body["target"], "window");
    assert_eq!(body["window"], "gnoblin-0000000000000007");
}

#[test]
fn a_request_leaves_the_preferences_file_as_the_user_left_it() {
    let dir = std::env::temp_dir().join(format!("bingux-capture-request-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store = Store::at(dir.join("capture.ini"));
    let mut s = setup_with(
        &GPU_KINDS,
        &[(ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)],
        Some(store.clone()),
    );
    s.core.set_option("kind", "recording");
    s.core.set_option("target", "window");
    s.core.request_interactive("r1");
    s.rig.turn();
    assert_eq!(s.core.tool().kind().name(), "screenshot");
    assert_eq!(s.core.tool().target().name(), "region");
    // Any click of the toolbar that saves the preferences, while the request is up.
    s.core.set_option("cursor", "true");
    let saved = store.load();
    assert_eq!(
        (saved.kind.name(), saved.target.name(), saved.cursor),
        ("recording", "window", true),
        "the file has the preferences, not what the request shows"
    );
    let status = answer(&s.core.status());
    assert_eq!(status["kind"], "recording", "and the status says the same");
    assert_eq!(status["target"], "window");
    s.core.close();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn nothing_opens_or_changes_over_a_recording_and_its_stop_stays() {
    let mut s = one_output();
    s.core.set_option("kind", "recording");
    s.core.open();
    s.rig.turn();
    let toolbar = cards(&s.rig)[1];
    tap(&s.rig, toolbar, "Return");
    s.rig.turn();
    let heard = s
        .script
        .borrow()
        .heard
        .clone()
        .expect("the worker was started");
    heard(Event::Starting);
    heard(Event::Recording {
        started: 1700.0,
        target: "screen".to_owned(),
        region: None,
    });
    assert_eq!(status(&s)["state"], "recording");
    // Every way to open the selector, or to change what it holds, is refused, and nothing moves.
    s.core.open();
    s.rig.turn();
    assert!(!s.core.is_open(), "the selector does not open over it");
    assert_eq!(
        status(&s)["state"],
        "recording",
        "the bar keeps its stop control"
    );
    assert_eq!(s.core.try_open(), Err(BUSY.to_owned()));
    assert_eq!(s.core.open_options(), Err(NO_CHANGE.to_owned()));
    assert_eq!(s.core.show("screenshot", "region"), Err(BUSY.to_owned()));
    assert_eq!(
        s.core
            .configure(&[("copy".to_owned(), "false".to_owned())], None),
        Err(NO_CHANGE.to_owned())
    );
    assert_eq!(
        s.core.tool().options.kind.name(),
        "recording",
        "no preference changed"
    );
    assert_eq!(
        s.script.borrow().started.len(),
        1,
        "no second capture was started, so the first has its handle still"
    );
    s.core.stop(Some(5.0));
    assert_eq!(s.script.borrow().stops, [Some(5.0)]);
}

#[test]
fn show_leaves_out_what_is_empty_and_refuses_what_is_not_a_choice() {
    let mut s = one_output();
    assert_eq!(s.core.show("", "window"), Ok(()));
    s.rig.turn();
    assert!(s.core.is_open());
    let state = status(&s);
    assert_eq!(state["target"], "window");
    assert_eq!(state["kind"], "screenshot", "an empty mode changes nothing");
    s.core.close();
    assert_eq!(s.core.show("recording", ""), Ok(()));
    let state = status(&s);
    assert_eq!(state["kind"], "recording");
    assert_eq!(state["target"], "window", "an empty target changes nothing");
    s.core.close();
    assert_eq!(
        s.core.show("gif", ""),
        Err("Unknown capture mode".to_owned())
    );
    assert_eq!(
        s.core.show("", "pane"),
        Err("Unknown capture target".to_owned())
    );
    assert_eq!(status(&s)["kind"], "recording", "a refusal changes nothing");
    // A recorder that cannot capture windows.
    s.script.borrow_mut().found = Found {
        ready: true,
        window: false,
        ..Found::default()
    };
    s.core.refresh_capabilities();
    assert_eq!(s.core.show("", "window"), Err(NO_WINDOW.to_owned()));
    assert_eq!(
        s.core
            .configure(&[("target".to_owned(), "window".to_owned())], None),
        Err(NO_WINDOW.to_owned())
    );
    assert_eq!(
        s.core
            .configure(&[("target".to_owned(), "screen".to_owned())], None),
        Ok(())
    );
    assert_eq!(status(&s)["target"], "screen");
}

#[test]
fn return_is_the_shutters_on_the_toolbar_and_the_focused_controls_on_the_settings_page() {
    let mut s = one_output();
    s.core.open();
    s.rig.turn();
    s.core.set_settings(true);
    s.rig.advance(Duration::from_millis(400));
    let keys = Modifiers::default();
    assert!(
        !s.core.key("Return", &keys, false),
        "the settings page leaves Return to the button, switch or row that has the keyboard"
    );
    assert!(!s.core.key("KP_Enter", &keys, false));
    assert!(s.script.borrow().started.is_empty());
    assert!(s.core.is_open(), "and nothing was taken");
    s.core.set_settings(false);
    s.rig.advance(Duration::from_millis(400));
    assert!(
        s.core.key("Return", &keys, false),
        "the toolbar's Return is the shutter's"
    );
    assert_eq!(s.script.borrow().started.len(), 1);
}

#[test]
fn return_is_not_the_shutters_while_a_press_is_held_on_the_region() {
    let mut s = one_output();
    s.core.open();
    s.rig.turn();
    let selector = cards(&s.rig)[0];
    press(&s.rig, selector, 100.0, 100.0);
    s.rig.turn();
    assert!(status(&s)["dragging"].as_bool().unwrap());
    assert!(
        !s.core.key("Return", &Modifiers::default(), false),
        "`!root.regionDragging`"
    );
    release(&s.rig, selector, 100.0, 100.0);
    s.rig.turn();
}

#[test]
fn the_settings_page_asked_for_while_the_picture_is_taken_is_the_page_the_selector_opens_on() {
    let mut s = one_output();
    let (frozen, files) = frozen("settings");
    s.script.borrow_mut().defer_preview = true;
    assert_eq!(s.core.open_options(), Ok(()));
    s.rig.turn();
    assert!(!s.core.is_open(), "the selector waits for the picture");
    assert_eq!(status(&s)["state"], "preparing");
    let late = s
        .script
        .borrow_mut()
        .pending
        .take()
        .expect("a preview was asked for");
    late(frozen);
    for _ in 0..30 {
        s.rig.advance(Duration::from_millis(20));
    }
    assert!(s.core.is_open());
    assert_eq!(
        status(&s)["optionsOpen"],
        true,
        "the page that was asked for is up"
    );
    let toolbar = cards(&s.rig)[1];
    assert_eq!(
        number(&s.rig, toolbar, "width"),
        360.0,
        "and the toolbar has grown to it"
    );
    // Closed before the picture came, the wish goes with it.
    s.core.close();
    s.script.borrow_mut().defer_preview = true;
    assert_eq!(s.core.open_options(), Ok(()));
    s.core.close();
    s.script.borrow_mut().defer_preview = false;
    s.core.open();
    s.rig.turn();
    assert_eq!(status(&s)["optionsOpen"], false);
    s.core.close();
    for file in files {
        let _ = std::fs::remove_file(file);
    }
}

#[test]
fn the_selector_goes_while_the_folder_chooser_is_up_and_comes_back_with_its_answer() {
    let mut s = one_output();
    s.core.open();
    s.rig.turn();
    s.core.set_settings(true);
    for _ in 0..30 {
        s.rig.advance(Duration::from_millis(20));
    }
    assert_eq!(cards(&s.rig).len(), 3);
    s.script.borrow_mut().defer_folder = true;
    s.core.choose_folder();
    s.rig.turn();
    assert!(
        cards(&s.rig).is_empty(),
        "the chooser would open behind the selector and the toolbar"
    );
    assert!(s.core.is_open(), "the tool is still open, only unseen");
    // A second click on the row while the chooser is up asks for no second chooser.
    s.core.choose_folder();
    assert_eq!(s.script.borrow().folders, 1);
    let answer = s
        .script
        .borrow_mut()
        .folder_pending
        .take()
        .expect("the chooser was asked for");
    answer(Ok(Some("/home/ada/Captures".to_owned())));
    s.rig.turn();
    assert_eq!(cards(&s.rig).len(), 3, "the cards are back");
    assert_eq!(status(&s)["optionsOpen"], true, "on the page they left");
    let options: serde_json::Value = serde_json::from_str(&s.core.options_json()).unwrap();
    assert_eq!(options["directory"], "/home/ada/Captures");
    // Asked again after the answer, it is asked.
    s.core.choose_folder();
    assert_eq!(s.script.borrow().folders, 2);
    // Cancelled: the cards come back and nothing changed.
    let answer = s.script.borrow_mut().folder_pending.take().unwrap();
    answer(Ok(None));
    s.rig.turn();
    assert_eq!(cards(&s.rig).len(), 3);
    // The shortcut closes the tool while the chooser is up; the answer then opens nothing.
    s.core.choose_folder();
    s.core.shortcut();
    assert!(!s.core.is_open());
    // The chooser is still up, but it belonged to the selector that went: a new selector may ask again.
    s.core.choose_folder();
    assert_eq!(s.script.borrow().folders, 4);
    let answer = s.script.borrow_mut().folder_pending.take().unwrap();
    answer(Ok(None));
    s.rig.turn();
    assert!(cards(&s.rig).is_empty());
}

#[test]
fn the_answer_of_a_chooser_left_behind_by_a_closed_selector_does_not_touch_the_newer_one() {
    let mut s = one_output();
    s.script.borrow_mut().defer_folder = true;
    s.core.open();
    s.rig.turn();
    s.core.choose_folder();
    // The selector is closed and opened again while the first chooser is still on screen, and the new selector asks for its own.
    s.core.shortcut();
    s.core.shortcut();
    s.rig.turn();
    assert!(s.core.is_open());
    assert_eq!(cards(&s.rig).len(), 3);
    s.core.choose_folder();
    s.rig.turn();
    assert!(cards(&s.rig).is_empty());
    assert_eq!(s.script.borrow().folders, 2);
    let stale = s.script.borrow_mut().folder_older.pop().expect("the first");
    stale(Ok(Some("/home/ada/Stale".to_owned())));
    s.rig.turn();
    assert!(
        cards(&s.rig).is_empty(),
        "the first chooser's answer does not bring the cards back over the second chooser"
    );
    s.core.choose_folder();
    assert_eq!(
        s.script.borrow().folders,
        2,
        "and the second is still the one up: no third is asked for"
    );
    let options: serde_json::Value = serde_json::from_str(&s.core.options_json()).unwrap();
    assert_ne!(options["directory"], "/home/ada/Stale");
    let fresh = s.script.borrow_mut().folder_pending.take().unwrap();
    fresh(Ok(Some("/home/ada/Fresh".to_owned())));
    s.rig.turn();
    assert_eq!(cards(&s.rig).len(), 3, "its own answer brings them back");
    let options: serde_json::Value = serde_json::from_str(&s.core.options_json()).unwrap();
    assert_eq!(options["directory"], "/home/ada/Fresh");
}

#[test]
fn the_outputs_are_read_when_the_selector_opens_and_when_they_change_and_not_on_every_publish() {
    let mut s = one_output();
    let idle = s.reads.get();
    s.core.open();
    s.rig.turn();
    let selector = cards(&s.rig)[0];
    let opened = s.reads.get();
    assert_eq!(opened, idle + 1, "one read for the opening");
    for step in 0..40 {
        s.rig
            .comp
            .pointer(selector.0, "motion", 100.0 + f64::from(step), 100.0, 0);
        s.rig.turn();
    }
    let before = s.core.card_rect().expect("the toolbar is up");
    assert_eq!(
        s.reads.get(),
        opened,
        "pointer moves and the card's place do not read the compositor"
    );
    s.outputs.borrow_mut()[0].x += 100.0;
    assert_eq!(
        s.core.card_rect().expect("the toolbar is up").x,
        before.x,
        "a change nobody announced is not looked for"
    );
    assert_eq!(s.reads.get(), opened);
    s.core.outputs_changed();
    assert_eq!(s.reads.get(), opened, "saying so reads nothing yet");
    let after = s.core.card_rect().expect("the toolbar is up");
    assert_eq!(after.x, before.x + 100.0, "the next look sees the change");
    assert_eq!(s.reads.get(), opened + 1);
    s.core.card_rect();
    assert_eq!(s.reads.get(), opened + 1, "and keeps it");
    s.core.close();
    s.rig.turn();
    s.core.open();
    s.rig.turn();
    assert_eq!(
        s.reads.get(),
        opened + 2,
        "each opening reads them again, without being told of a change"
    );
}

/// The opacities written to a card's node, in order.
fn opacities(rig: &Rig, node: Nid) -> Vec<f64> {
    rig.comp
        .ops()
        .into_iter()
        .filter_map(|op| match op {
            TxOp::Set {
                node: n,
                key,
                value: MirrorValue::Double(to),
                ..
            } if n == node.0 && key == "opacity" => Some(to),
            _ => None,
        })
        .collect()
}

#[test]
fn the_cards_wait_for_the_frozen_picture_and_are_shown_together_once_it_is_in() {
    let mut s = one_output();
    let (frozen, files) = frozen("veil");
    s.script.borrow_mut().frozen = frozen;
    s.core.open();
    s.rig.turn();
    let nodes = cards(&s.rig);
    assert_eq!(
        nodes.len(),
        3,
        "the selector, the toolbar and its close button"
    );
    for node in &nodes {
        assert_eq!(
            opacities(&s.rig, *node).first(),
            Some(&0.0),
            "a card is made invisible before it has a picture to show: its opacity was written {:?}",
            opacities(&s.rig, *node)
        );
    }
    // The pictures are read on a worker, so they land in real time; the veil gives up after 750 ms of the tool's own time, which the
    // loop stays well short of.
    let end = std::time::Instant::now() + Duration::from_secs(5);
    let mut waited = Duration::ZERO;
    while !nodes
        .iter()
        .all(|node| opacities(&s.rig, *node).last() == Some(&1.0))
    {
        assert!(
            std::time::Instant::now() < end,
            "the cards were never shown"
        );
        assert!(
            waited < Duration::from_millis(600),
            "the veil ended by its time limit, not by the picture"
        );
        std::thread::sleep(Duration::from_millis(10));
        s.rig.advance(Duration::from_millis(20));
        waited += Duration::from_millis(20);
    }
    for node in &nodes {
        assert_eq!(
            opacities(&s.rig, *node),
            [0.0, 1.0],
            "hidden once, shown once"
        );
    }
    s.core.close();
    let _ = std::fs::remove_dir_all(files[0].parent().unwrap());
}

#[test]
fn a_selector_with_no_frozen_picture_is_never_held_back() {
    let mut s = one_output();
    s.core.open();
    s.rig.turn();
    for node in cards(&s.rig) {
        assert!(
            opacities(&s.rig, node).is_empty(),
            "nothing to wait for, so no write of the card's opacity"
        );
    }
}

#[test]
fn the_veil_counts_from_the_opening_and_ends_at_its_deadline_whether_or_not_a_card_is_ticked() {
    let mut s = one_output();
    let (frozen, files) = frozen("deadline");
    s.script.borrow_mut().frozen = frozen;
    assert_eq!(s.core.veil_deadline(), None, "nothing is held while closed");
    s.core.open();
    // No turn has been taken: no card was ticked, and the deadline is already there.
    let deadline = s
        .core
        .veil_deadline()
        .expect("the cards are held from the moment they open");
    s.core.veil_check(deadline - Duration::from_millis(1));
    assert_eq!(
        s.core.veil_deadline(),
        Some(deadline),
        "a moment before the deadline they are still held"
    );
    s.core.veil_check(deadline);
    assert_eq!(
        s.core.veil_deadline(),
        None,
        "at the deadline they are shown"
    );
    s.rig.turn();
    let nodes = cards(&s.rig);
    assert_eq!(
        nodes.len(),
        3,
        "the selector, the toolbar and its close button"
    );
    for node in nodes {
        // Both writes were made before the turn, so the compositor sees the last of them.
        assert_eq!(
            opacities(&s.rig, node).last(),
            Some(&1.0),
            "shown, with no wait for a tick"
        );
    }
    s.core.close();
    let _ = std::fs::remove_dir_all(files[0].parent().unwrap());
}

/// What the card was, turn by turn, while it moved between its pages.
struct Turn {
    /// How long after the first turn of the motion this one is, in milliseconds.
    at: f64,
    card: (f64, f64, f64, f64),
    close: (f64, f64, f64, f64),
    /// The size of the last picture the compositor took for the card.
    picture: (u32, u32),
    /// The place and size the tool says its card has.
    held: (f64, f64, f64, f64),
}

/// A turn of 16 ms (a frame at 60 Hz), `count` times, after `act`.
fn walk(
    s: &mut Setup,
    toolbar: Nid,
    close: Nid,
    count: usize,
    act: impl FnOnce(&Setup),
) -> Vec<Turn> {
    act(s);
    (0..count)
        .map(|step| {
            s.rig.advance(Duration::from_millis(16));
            // A root paces its frames on the machine's clock, which the rig's hand-moved clock is not: a turn can end with the
            // tool's card a frame ahead of the one the compositor took. Turns at the same time let the compositor catch up
            // without moving the motion.
            for _ in 0..8 {
                let held = s.core.card_rect().expect("the toolbar is up");
                let held = (held.x, held.y, held.width, held.height);
                if held == rect(&s.rig, toolbar) {
                    break;
                }
                s.rig.turn();
            }
            let picture = s
                .rig
                .stage()
                .picture(toolbar)
                .expect("the card has a picture");
            let held = s.core.card_rect().expect("the toolbar is up");
            Turn {
                at: step as f64 * 16.0,
                card: rect(&s.rig, toolbar),
                close: rect(&s.rig, close),
                picture: (picture.width, picture.height),
                held: (held.x, held.y, held.width, held.height),
            }
        })
        .collect()
}

/// Out cubic, as `Easing.OutCubic`.
fn out_cubic(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0) - 1.0;
    t * t * t + 1.0
}

/// Holds every turn of a swap to what the QML's toolbar has: the card, its picture, the tool's idea of it and the close button on
/// the same place, on whole pixels, the bottom edge on one row and the middle on one column, and the width and the height at the
/// out-cubic share of the way (`resizeProgress`, 180 ms, from the page the swap goes to).
fn assert_swap(turns: &[Turn], from: (f64, f64), to: (f64, f64), label: &str) {
    let bottom = 1080.0 - 24.0;
    for turn in turns {
        let (x, y, width, height) = turn.card;
        for number in [x, y, width, height] {
            assert_eq!(
                number,
                number.round(),
                "{label}: {number} is not a whole pixel at {} ms: {:?}",
                turn.at,
                turn.card
            );
        }
        assert_eq!(
            y + height,
            bottom,
            "{label}: the bottom edge moved at {} ms: {:?}",
            turn.at,
            turn.card
        );
        assert!(
            (x * 2.0 + width - 1920.0).abs() <= 1.0,
            "{label}: the card left the middle at {} ms: {:?}",
            turn.at,
            turn.card
        );
        assert_eq!(
            turn.picture,
            (width as u32, height as u32),
            "{label}: the picture is not the card's size at {} ms",
            turn.at
        );
        assert_eq!(
            turn.held, turn.card,
            "{label}: the tool and the compositor disagree at {} ms",
            turn.at
        );
        assert_eq!(
            turn.close,
            (x + width - 16.0, y - 16.0, 32.0, 32.0),
            "{label}: the close button is off the card's corner at {} ms",
            turn.at
        );
        let share = out_cubic(turn.at / 180.0);
        let want = (
            from.0 + (to.0 - from.0) * share,
            from.1 + (to.1 - from.1) * share,
        );
        assert!(
            (width - want.0).abs() <= 1.5 && (height - want.1).abs() <= 1.5,
            "{label}: at {} ms the card is {width} by {height}, the curve has {:.1} by {:.1}",
            turn.at,
            want.0,
            want.1
        );
    }
    let sizes: Vec<_> = turns
        .iter()
        .map(|turn| (turn.card.2, turn.card.3))
        .collect();
    let grows = to.0 >= from.0;
    assert!(
        sizes.windows(2).all(|pair| if grows {
            pair[1].0 >= pair[0].0 && pair[1].1 >= pair[0].1
        } else {
            pair[1].0 <= pair[0].0 && pair[1].1 <= pair[0].1
        }),
        "{label}: the card turned back: {sizes:?}"
    );
    let last = turns.last().expect("turns").card;
    assert_eq!(
        (last.2, last.3),
        to,
        "{label}: the card ends at the page's size"
    );
}

#[test]
fn the_card_grows_and_shrinks_between_its_pages_on_the_curve_and_whole_pixels_every_turn() {
    let mut s = one_output();
    s.core.open();
    s.rig.turn();
    let nodes = cards(&s.rig);
    let (toolbar, close) = (nodes[1], nodes[2]);
    let compact = (320.0, 176.0);
    let turns = walk(&mut s, toolbar, close, 16, |s| s.core.set_settings(true));
    let settings = turns.last().expect("turns").card;
    let settings = (settings.2, settings.3);
    assert_eq!(settings.0, 360.0);
    assert_swap(&turns, compact, settings, "to the settings page");
    assert!(
        turns
            .iter()
            .filter(|turn| turn.card.2 > 320.0 && turn.card.2 < 360.0)
            .count()
            >= 6,
        "the card is part of the way for most of the 180 ms"
    );
    let turns = walk(&mut s, toolbar, close, 16, |s| s.core.set_settings(false));
    assert_swap(&turns, settings, compact, "back to the toolbar");
}

#[test]
fn a_swap_turned_back_half_way_goes_on_from_where_the_card_is() {
    let mut s = one_output();
    s.core.open();
    s.rig.turn();
    let nodes = cards(&s.rig);
    let (toolbar, close) = (nodes[1], nodes[2]);
    let forward = walk(&mut s, toolbar, close, 5, |s| s.core.set_settings(true));
    let at = forward.last().expect("turns").card;
    let back = walk(&mut s, toolbar, close, 16, |s| s.core.set_settings(false));
    let first = back[0].card;
    assert!(
        (first.2 - at.2).abs() <= 10.0 && first.2 < 360.0 && first.2 > 320.0,
        "the card did not jump: it was {at:?}, then {first:?}"
    );
    let widths: Vec<f64> = back.iter().map(|turn| turn.card.2).collect();
    assert!(
        widths.windows(2).all(|pair| pair[1] <= pair[0]),
        "it shrinks all the way back: {widths:?}"
    );
    assert_eq!(back.last().expect("turns").card.2, 320.0);
    for turn in &back {
        assert_eq!(
            turn.card.1 + turn.card.3,
            1080.0 - 24.0,
            "the bottom edge stays: {:?}",
            turn.card
        );
        assert_eq!(turn.picture, (turn.card.2 as u32, turn.card.3 as u32));
    }
}
