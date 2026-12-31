//! Contract tests of the workspace change label: its card against Gnoblin's test compositor.
//!
//! They assert what pixels cannot show: which output the card opens on, where it stands over the dock, that it takes no input and
//! no keyboard, that a change replaces the card that is up, that the hold ends it, and the fade each way. The compositor applies
//! the real write rules, so a write the schema refuses fails a test with its reason.
#[path = "../../../host/tests/support/mod.rs"]
mod support;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use bingux_shell_host::dock_edge::Edge;
use bingux_shell_host::panels::Dismissals;
use bingux_shell_host::{Anchor, Band, Caps, Nid, PopupId, Size, SurfaceSpec};
use bingux_shell_window_tools::carrier;
use bingux_shell_window_tools::live::{Desktop, Info};
use bingux_shell_window_tools::rows::Action;
use bingux_shell_window_tools::tools::{Callbacks, Tools};
use bingux_shell_window_tools::workspace::{self, Workspace};
use gnoblin_tree_client::tree_mirror::{MirrorValue, TxOp};
use support::{Rig, SOFTWARE_KINDS};

const ONE: u64 = 30;
const TWO: u64 = 31;

/// A desktop with one focus the test moves.
#[derive(Default)]
struct Focus {
    centre: Cell<Option<(f64, f64)>>,
    /// The one window `info` knows.
    window: Cell<Option<u64>>,
}

impl Desktop for Focus {
    fn info(&self, id: u64) -> Option<Info> {
        (self.window.get() == Some(id)).then(|| Info {
            id,
            title: "Terminal".to_owned(),
            app_id: "terminal".to_owned(),
            facts: bingux_shell_window_tools::rows::Facts {
                can: bingux_shell_window_tools::rows::Can::default(),
                minimised: false,
                maximised: false,
                above: false,
                workspace: None,
                workspaces: 1,
                output: None,
            },
            outputs: Vec::new(),
        })
    }
    fn act(&self, _id: u64, _action: Action) -> bool {
        false
    }
    fn kill(&self, _id: u64) {}
    fn focused(&self) -> Option<(u64, (f64, f64))> {
        None
    }
    fn focused_centre(&self) -> Option<(f64, f64)> {
        self.centre.get()
    }
}

type Later = Rc<RefCell<Vec<(Duration, Box<dyn FnOnce()>)>>>;

struct Harness {
    rig: Rig,
    tools: Rc<Tools>,
    focus: Rc<Focus>,
    later: Later,
}

/// An output as the rig takes it: node, connector, (x, y, width, height) and scale.
type Output = (u64, &'static str, (f64, f64, f64, f64), f64);

fn two_outputs() -> [Output; 2] {
    [
        (ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0),
        (TWO, "HDMI-A-1", (1920.0, 0.0, 1280.0, 720.0), 2.0),
    ]
}

fn harness_with(outputs: &[Output], software: bool) -> Harness {
    let mut rig = if software {
        Rig::with_kinds(outputs, &SOFTWARE_KINDS)
    } else {
        Rig::new(outputs)
    };
    let carriers: carrier::Carriers = Rc::new(RefCell::new(BTreeMap::new()));
    let dismissals = Dismissals::default();
    let mut spec = SurfaceSpec::new(
        "bingux-window-tools",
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
    let (factory_carriers, factory_dismissals) = (Rc::clone(&carriers), dismissals.clone());
    rig.shell.add_surface(
        spec,
        Box::new(move |attach| {
            carrier::content(
                attach,
                &factory_carriers,
                &factory_dismissals,
                Rc::new(|| {}),
            )
        }),
    );
    let focus = Rc::new(Focus::default());
    let later: Later = Rc::new(RefCell::new(Vec::new()));
    let handle = rig.shell.handle();
    let caps_handle = handle.clone();
    let queue = Rc::clone(&later);
    let tools = Tools::new(
        handle,
        rig.shell.waker(),
        Rc::clone(&focus) as Rc<dyn Desktop>,
        carriers,
        dismissals,
        Callbacks {
            menu_opened: Rc::new(|| {}),
            caps: Rc::new(move || -> Caps { caps_handle.caps() }),
            after: Rc::new(move |wait, run| queue.borrow_mut().push((wait, run))),
            log: Rc::new(|_| {}),
        },
    );
    rig.start();
    rig.turn();
    Harness {
        rig,
        tools,
        focus,
        later,
    }
}

fn harness() -> Harness {
    harness_with(&two_outputs(), false)
}

fn workspace(number: u32, name: &str) -> Workspace {
    Workspace {
        id: format!("w{number}"),
        number,
        name: name.to_owned(),
    }
}

impl Harness {
    /// Takes turns in real time while the card's text engine and first frame come from a worker.
    fn settle(&mut self) {
        for _ in 0..60 {
            self.rig.turn();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn change(&mut self, number: u32, name: &str) {
        self.tools.workspace_changed(workspace(number, name));
        self.rig.turn();
    }

    fn popup(&self) -> PopupId {
        let popups = self.rig.shell.open_popups();
        assert_eq!(popups.len(), 1, "one label is one popup");
        popups[0]
    }

    fn node(&self) -> Nid {
        self.rig
            .shell
            .popup_node(self.popup())
            .expect("the popup has a node")
    }

    /// Runs the holds that were asked for, as the compositor's timer would.
    fn hold_ends(&mut self) {
        let due: Vec<_> = self.later.borrow_mut().drain(..).collect();
        for (_, run) in due {
            run();
        }
        self.rig.turn();
    }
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

#[test]
fn a_change_opens_one_card_on_the_first_output_when_no_window_has_the_keyboard() {
    let mut h = harness();
    h.change(2, "Work");
    h.settle();
    let rect = h.rig.shell.popup_rect(h.popup()).unwrap();
    assert_eq!(rect.width, 360.0, "the OSD's width");
    assert!(
        (rect.x - (1920.0 - 360.0) / 2.0).abs() <= 1.0,
        "centred on the first output: {rect:?}"
    );
    // The dock's top is 104 px up and the card stands 2 x gap (16 px) above it.
    assert!(
        (rect.y + rect.height - (1080.0 - 104.0 - 16.0)).abs() <= 1.0,
        "the card's bottom edge is 120 px up: {rect:?}"
    );
    assert_eq!(h.rig.warnings(), Vec::<String>::new());
}

#[test]
fn the_card_takes_no_input() {
    let mut h = harness();
    h.change(2, "Work");
    h.settle();
    assert_eq!(
        h.rig.comp.value(h.node().0, "input"),
        Some(MirrorValue::Bool(false)),
        "a click under the card reaches the window"
    );
}

#[test]
fn the_card_is_on_the_output_of_the_focused_window() {
    let mut h = harness();
    h.focus.centre.set(Some((2500.0, 300.0)));
    h.change(2, "Work");
    h.settle();
    let rect = h.rig.shell.popup_rect(h.popup()).unwrap();
    assert_eq!(rect.width, 360.0);
    assert!(
        (rect.x - (1920.0 + (1280.0 - 360.0) / 2.0)).abs() <= 1.0,
        "centred on the second output: {rect:?}"
    );
    assert!(
        (rect.y + rect.height - (720.0 - 120.0)).abs() <= 1.0,
        "bottom edge 120 px up on a 720 px output: {rect:?}"
    );
}

#[test]
fn with_no_focused_window_the_card_stays_on_the_output_it_last_was_on() {
    let mut h = harness();
    h.focus.centre.set(Some((2500.0, 300.0)));
    h.change(2, "Work");
    h.settle();
    h.hold_ends();
    h.focus.centre.set(None);
    h.change(1, "Main");
    h.settle();
    let rect = h.rig.shell.popup_rect(h.popup()).unwrap();
    assert!(rect.x >= 1920.0, "still on the second output: {rect:?}");
}

#[test]
fn an_output_narrower_than_the_card_leaves_the_padding_clear_at_each_side() {
    let mut h = harness_with(&[(ONE, "DP-1", (0.0, 0.0, 300.0, 600.0), 1.0)], false);
    h.change(1, "Main");
    h.settle();
    let rect = h.rig.shell.popup_rect(h.popup()).unwrap();
    assert_eq!(rect.width, 268.0, "300 less 16 px each side");
    assert_eq!(rect.x, 16.0);
}

#[test]
fn a_change_while_the_label_is_up_replaces_it_and_restarts_the_hold() {
    let mut h = harness();
    h.change(2, "Work");
    h.settle();
    let first = h.popup();
    h.change(3, "Mail");
    assert_eq!(h.popup(), first, "the card that is up says the new words");
    assert_eq!(h.later.borrow().len(), 2, "each change starts a hold");
    assert!(
        h.later
            .borrow()
            .iter()
            .all(|(wait, _)| *wait == workspace::HOLD)
    );
    // The hold of the first change ran out; the second one's has not.
    let (_, old) = h.later.borrow_mut().remove(0);
    old();
    h.rig.turn();
    assert_eq!(
        h.rig.shell.open_popups().len(),
        1,
        "an older hold does not end a newer label"
    );
    h.hold_ends();
    assert!(
        h.rig.shell.open_popups().is_empty(),
        "the last hold ends it"
    );
}

#[test]
fn a_change_on_another_output_moves_the_card_there() {
    let mut h = harness();
    h.change(2, "Work");
    h.settle();
    assert!(h.rig.shell.popup_rect(h.popup()).unwrap().x < 1920.0);
    h.focus.centre.set(Some((2500.0, 300.0)));
    h.change(3, "Mail");
    h.settle();
    assert!(h.rig.shell.popup_rect(h.popup()).unwrap().x >= 1920.0);
}

#[test]
fn a_change_with_no_workspace_in_it_shows_nothing() {
    let mut h = harness();
    h.tools.workspace_changed(Workspace {
        id: String::new(),
        number: 1,
        name: "x".into(),
    });
    h.rig.turn();
    assert!(h.rig.shell.open_popups().is_empty());
    assert!(h.later.borrow().is_empty());
}

#[test]
fn the_card_fades_in_over_160_ms_and_out_over_180_ms() {
    let mut h = harness();
    h.change(2, "Work");
    h.settle();
    let node = h.node();
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while timed(&h.rig, node, "opacity").is_empty() && std::time::Instant::now() < end {
        h.rig.turn();
        std::thread::sleep(Duration::from_millis(2));
    }
    let fades = timed(&h.rig, node, "opacity");
    assert!(
        fades.contains(&(1.0, 0.16)),
        "opacity to 1 over 160 ms: {fades:?}"
    );
    h.hold_ends();
    let fades = timed(&h.rig, node, "opacity");
    assert!(
        fades.contains(&(0.0, 0.18)),
        "opacity to 0 over 180 ms: {fades:?}"
    );
}

#[test]
fn a_renderer_with_no_effects_shows_and_hides_the_card_at_once() {
    let mut h = harness_with(&two_outputs(), true);
    h.change(2, "Work");
    h.settle();
    let node = h.node();
    assert!(
        timed(&h.rig, node, "opacity").is_empty(),
        "no motion without program effects"
    );
    h.hold_ends();
    assert!(h.rig.shell.open_popups().is_empty());
}

#[test]
fn the_card_stands_over_the_dock_edge_the_dock_reports() {
    let mut h = harness();
    // An icon of 80: the dock's surface is 112 high and 8 off the edge, so the card is 120 + 8 + 16 up
    // (`dockTopFromBottom + dockPadding + gap * 2`).
    h.tools.follow_dock(&Edge {
        output: "DP-1".to_owned(),
        top: 120.0,
        visible: true,
    });
    h.change(2, "Work");
    h.settle();
    let rect = h.rig.shell.popup_rect(h.popup()).unwrap();
    assert!(
        (rect.y + rect.height - (1080.0 - 144.0)).abs() <= 1.0,
        "the card's bottom edge is 144 px up: {rect:?}"
    );
    h.hold_ends();
    // An icon of 32 (edge 72): the card follows the dock down, 96 px up; and back to 120 (`dockTopFromBottom` 96 + 8 + 16, `shell.qml:334`) when the dock is gone, as in the QML with `desktop.dock` off.
    h.tools.follow_dock(&Edge {
        output: "DP-1".to_owned(),
        top: 72.0,
        visible: true,
    });
    h.change(1, "Main");
    h.settle();
    let rect = h.rig.shell.popup_rect(h.popup()).unwrap();
    assert!(
        (rect.y + rect.height - (1080.0 - 96.0)).abs() <= 1.0,
        "{rect:?}"
    );
    h.hold_ends();
    h.tools.follow_dock(&Edge::absent());
    h.change(2, "Work");
    h.settle();
    let rect = h.rig.shell.popup_rect(h.popup()).unwrap();
    assert!(
        (rect.y + rect.height - (1080.0 - 120.0)).abs() <= 1.0,
        "{rect:?}"
    );
}

#[test]
fn a_window_menu_request_opens_the_menu_of_the_named_window_at_the_point() {
    let mut h = harness();
    h.focus.window.set(Some(7));
    let said = h
        .tools
        .request_menu(r#"{"menu_type":"wm","window_id":"7","x":400,"y":300,"menu_context":"c1"}"#);
    assert_eq!(said, r#"{"ok":true}"#);
    h.rig.turn();
    h.rig.turn();
    assert!(
        !h.rig.shell.open_popups().is_empty(),
        "the menu is up as a popup"
    );
}

#[test]
fn a_window_menu_request_that_cannot_be_met_says_why_and_opens_nothing() {
    let mut h = harness();
    h.focus.window.set(Some(7));
    let error = |payload: &str| -> String {
        let said: serde_json::Value =
            serde_json::from_str(&h.tools.request_menu(payload)).expect("JSON");
        assert_eq!(said["ok"], false, "{payload}");
        said["error"].as_str().expect("text").to_owned()
    };
    assert_eq!(error("nonsense"), "The window-menu request is not JSON");
    assert_eq!(
        error(r#"{"menu_type":"other","window_id":"7","x":1,"y":1}"#),
        "Invalid window-menu request"
    );
    assert_eq!(
        error(r#"{"menu_type":"wm","window_id":7,"x":1,"y":1}"#),
        "Invalid window-menu request",
        "the window id is text"
    );
    assert_eq!(
        error(r#"{"menu_type":"wm","window_id":"7","x":"1","y":1}"#),
        "Invalid window-menu request"
    );
    assert_eq!(
        error(r#"{"menu_type":"wm","window_id":"8","x":1,"y":1}"#),
        "The requested window no longer exists"
    );
    assert_eq!(
        error(r#"{"menu_type":"wm","window_id":"7","x":-500,"y":-500}"#),
        "The requested window-menu screen is no longer available"
    );
    h.rig.turn();
    assert!(h.rig.shell.open_popups().is_empty());
}

#[test]
fn an_application_menu_request_opens_no_window_menu() {
    let mut h = harness();
    h.focus.window.set(Some(7));
    assert_eq!(
        h.tools.request_menu(r#"{"menu_type":"app"}"#),
        r#"{"ok":true}"#
    );
    h.rig.turn();
    assert!(h.rig.shell.open_popups().is_empty());
}
