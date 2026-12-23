//! Contract tests of the Control Centre plugin: its surface library against Gnoblin's test compositor, with no service behind it.
//!
//! They assert what pixels cannot show: the overlay of a session action on each output and the compositor-side fade it plays,
//! the card's node, its place under the control that opened it and its size, the keyboard it takes, what Escape and the back
//! key do, and that the card is gone when it is closed.
#[path = "../../../host/tests/support/mod.rs"]
mod support;

use std::time::{Duration, Instant};

use bingux_shell_control_centre::model::{Hub, Model, Page, SessionAction};
use bingux_shell_control_centre::plugin::Plugin;
use bingux_shell_control_centre::ui::Actions;
use bingux_shell_host::Rect;
use bingux_shell_host::dock_edge::Edge;
use gnoblin_tree_client::tree_mirror::{MirrorValue, TxOp};
use support::Rig;

const ONE: u64 = 30;
const TWO: u64 = 31;

/// An output of the test compositor: its id, name, rectangle and scale.
type Output<'a> = (u64, &'a str, (f64, f64, f64, f64), f64);

fn setup(outputs: &[Output]) -> (Rig, std::rc::Rc<Plugin>, Hub) {
    let mut rig = Rig::new(outputs);
    let hub = Hub::new(Model::new());
    let plugin = Plugin::new(
        None,
        hub.clone(),
        std::env::temp_dir().join("bingux-cc-contract"),
    );
    plugin.install(&mut rig.shell);
    rig.start();
    rig.turn();
    (rig, plugin, hub)
}

fn one_output() -> [Output<'static>; 1] {
    [(ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]
}

const OUTPUT: Rect = Rect {
    x: 0.0,
    y: 0.0,
    width: 1920.0,
    height: 1080.0,
};

#[test]
fn each_output_has_a_clear_session_overlay_on_the_overlay_band() {
    let (rig, _plugin, _hub) = setup(&[
        (ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0),
        (TWO, "DP-2", (1920.0, 0.0, 1280.0, 720.0), 2.0),
    ]);
    for output in ["DP-1", "DP-2"] {
        let node = rig.node(&format!("bingux-session-fade {output}"));
        assert_eq!(
            rig.comp.number(node.0, "opacity"),
            0.0,
            "{output}: clear at rest"
        );
    }
    assert!(rig.warnings().is_empty(), "{:?}", rig.warnings());
}

#[test]
fn the_card_opens_under_its_control_with_the_right_edges_aligned() {
    let (mut rig, plugin, _hub) = setup(&one_output());
    plugin.open_on(OUTPUT, Some(Rect::new(1800.0, 0.0, 71.0, 32.0)));
    rig.turn();
    let popups = rig.shell.open_popups();
    assert_eq!(popups.len(), 1);
    let rect = rig.shell.popup_rect(popups[0]).expect("a placed card");
    assert_eq!((rect.x, rect.y, rect.width), (1455.0, 40.0, 416.0));
    assert!(plugin.is_open());
    assert!(rig.warnings().is_empty(), "{:?}", rig.warnings());
}

#[test]
fn the_card_opens_from_0_9_about_its_top_edge_over_160_ms_on_one_track() {
    let (mut rig, plugin, _hub) = setup(&one_output());
    rig.comp.clear_sent();
    plugin.open_on(OUTPUT, Some(Rect::new(1800.0, 0.0, 71.0, 32.0)));
    rig.turn();
    let popups = rig.shell.open_popups();
    let node = rig.shell.popup_node(popups[0]).expect("the card's node");
    let frame = rig.comp.parent_of(node.0).expect("the card's frame");
    let ops = rig.comp.ops();
    let sets = |target: u64, key: &str, timed: bool| -> Vec<(MirrorValue, Option<f64>)> {
        ops.iter()
            .filter_map(|op| match op {
                TxOp::Set {
                    node: n,
                    key: k,
                    value,
                    seconds,
                    ..
                } if n == &target && k == key && seconds.is_some() == timed => {
                    Some((value.clone(), *seconds))
                }
                _ => None,
            })
            .collect()
    };
    assert_eq!(
        sets(frame, "scale", false),
        [(MirrorValue::List(vec![0.9, 0.9, 1.0]), None)],
        "it starts at 0.9 of its size"
    );
    assert_eq!(
        sets(frame, "scale", true),
        [(MirrorValue::List(vec![1.0, 1.0, 1.0]), Some(0.16))],
        "and grows to full size over 160 ms"
    );
    // The pivot of the compositor's scale is the middle of the frame's rectangle, and that is the card's top edge: nothing else
    // has to move for the top edge to stay where it is.
    let rect = rig.shell.popup_rect(popups[0]).expect("a placed card");
    let (frame_y, frame_height) = (
        rig.comp.number(frame, "y"),
        rig.comp.number(frame, "height"),
    );
    assert_eq!(
        frame_y + frame_height / 2.0,
        rect.y,
        "the pivot is the top edge"
    );
    assert_eq!(
        frame_y + rig.comp.number(node.0, "y"),
        rect.y,
        "where the card is"
    );
    for target in [frame, node.0] {
        assert!(
            sets(target, "y", true).is_empty() && sets(target, "y", false).len() <= 1,
            "the card is placed once and never lifted: {:?}",
            sets(target, "y", false)
        );
    }
}

#[test]
fn a_renderer_that_cannot_blur_opens_and_closes_the_card_at_once() {
    // The software renderer has no `program` effect: the QML's `Theme.reducedMotion` is then on, with no open or close motion.
    let mut rig = Rig::with_kinds(&one_output(), &support::SOFTWARE_KINDS);
    let hub = Hub::new(Model::new());
    let plugin = Plugin::new(
        None,
        hub.clone(),
        std::env::temp_dir().join("bingux-cc-contract"),
    );
    plugin.install(&mut rig.shell);
    rig.start();
    rig.turn();
    rig.comp.clear_sent();
    plugin.open_on(OUTPUT, Some(Rect::new(1800.0, 0.0, 71.0, 32.0)));
    rig.turn();
    let popups = rig.shell.open_popups();
    let node = rig.shell.popup_node(popups[0]).expect("the card's node");
    let frame = rig.comp.parent_of(node.0).expect("the card's frame");
    let timed = rig.comp.ops().into_iter().any(
        |op| matches!(op, TxOp::Set { node: n, seconds: Some(_), .. } if n == node.0 || n == frame),
    );
    assert!(!timed, "no timed write: it is there at once");
    let hidden = rig.comp.ops().into_iter().any(|op| {
        matches!(op, TxOp::Set { node: n, key, value: MirrorValue::Double(v), .. }
            if n == node.0 && key == "opacity" && v == 0.0)
    });
    assert!(!hidden, "and it never starts invisible");
    plugin.key("Escape");
    rig.turn();
    assert!(!rig.comp.exists(node.0), "and goes at once");
    assert!(rig.warnings().is_empty(), "{:?}", rig.warnings());
}

#[test]
fn escape_goes_back_a_page_and_then_closes_the_card() {
    let (mut rig, plugin, hub) = setup(&one_output());
    plugin.open_on(OUTPUT, None);
    rig.turn();
    Actions::page(plugin.as_ref(), Some(Page::Bluetooth), false);
    assert_eq!(hub.model.view.peek().page, Some(Page::Bluetooth));
    plugin.key("Escape");
    assert_eq!(
        hub.model.view.peek().page,
        None,
        "the first Escape leaves the page"
    );
    assert!(plugin.is_open());
    plugin.key("Escape");
    rig.turn();
    assert!(!plugin.is_open(), "the second closes the card");
    assert!(rig.shell.open_popups().is_empty());
}

#[test]
fn a_session_action_fades_the_overlay_in_over_300_ms_along_in_out_cubic() {
    let (mut rig, plugin, hub) = setup(&one_output());
    Actions::session_choose(plugin.as_ref(), Some(SessionAction::Reboot));
    Actions::session_run(plugin.as_ref(), SessionAction::Reboot);
    rig.turn();
    let node = rig.node("bingux-session-fade DP-1");
    let fades: Vec<f64> = rig
        .comp
        .ops()
        .into_iter()
        .filter_map(|op| match op {
            TxOp::Set {
                node: n,
                key,
                value: MirrorValue::Double(to),
                seconds: Some(seconds),
                ..
            } if n == node.0 && key == "opacity" => Some(to + seconds),
            _ => None,
        })
        .collect();
    assert!(
        fades.contains(&1.3),
        "one write to opacity 1 over 0.3 s, got {fades:?}"
    );
    assert!(hub.model.view.peek().session.busy);
}

#[test]
fn a_session_action_puts_the_overlay_over_the_card_so_the_whole_screen_goes_black() {
    let (mut rig, plugin, _hub) = setup(&one_output());
    let fade = rig.node("bingux-session-fade DP-1");
    plugin.open_on(OUTPUT, Some(Rect::new(1800.0, 0.0, 71.0, 32.0)));
    rig.turn();
    let order = |rig: &Rig| rig.comp.children(gnoblin_testkit::compositor::ROOT);
    assert_ne!(
        order(&rig).last(),
        Some(&fade.0),
        "the card's popup is made after the overlay, so it is over it until a session action starts"
    );
    Actions::session_run(plugin.as_ref(), SessionAction::Reboot);
    rig.turn();
    assert_eq!(
        order(&rig).last(),
        Some(&fade.0),
        "the overlay is raised over the card"
    );
}

#[test]
fn a_refused_session_request_brings_the_screen_back_and_says_so() {
    let (mut rig, plugin, hub) = setup(&one_output());
    // `gnoblinctl` is not on the test machine's path, so the request fails at once.
    Actions::session_run(plugin.as_ref(), SessionAction::Suspend);
    let mut said = String::new();
    for _ in 0..60 {
        std::thread::sleep(Duration::from_millis(50));
        // No host runs the plugin's timers or posts a worker's answer here: the test does both.
        plugin.advance_session(Instant::now());
        plugin.deliver();
        rig.turn();
        said = hub.model.view.peek().session.error.clone();
        if !said.is_empty() {
            break;
        }
    }
    assert_eq!(said, "Could not complete this request. Try again.");
    assert!(!hub.model.view.peek().session.busy);
}

/// Runs what the plugin's workers have posted until `done` holds, for at most five seconds.
fn deliver_until(plugin: &Plugin, mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        plugin.deliver();
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

#[test]
fn the_bluetooth_tile_follows_an_adapter_that_appears_after_the_card_opened() {
    use bingux_system::bluetooth::{Adapter, State};
    use std::sync::{Arc, Mutex};

    let (mut rig, plugin, hub) = setup(&one_output());
    let state = Arc::new(Mutex::new(State {
        adapter: None,
        blocked: None,
        devices: Vec::new(),
    }));
    let seen = Arc::clone(&state);
    plugin.use_bluetooth(Arc::new(move || {
        Ok(seen.lock().expect("the fake adapter").clone())
    }));
    plugin.open_on(OUTPUT, None);
    rig.turn();
    plugin.deliver();
    assert!(
        !hub.model.data.peek().bluetooth.adapter,
        "there is no adapter when the card opens"
    );
    // The adapter turns up while the card is open, with nothing opening the Bluetooth page.
    state.lock().expect("the fake adapter").adapter = Some(Adapter {
        powered: true,
        discoverable: false,
        discovering: false,
        alias: "test".to_owned(),
    });
    plugin.poll_at(Instant::now() + Duration::from_secs(10));
    assert!(
        deliver_until(&plugin, || hub.model.data.peek().bluetooth.adapter),
        "the card read Bluetooth again by itself"
    );
    assert!(
        hub.model.data.peek().bluetooth.powered,
        "and the tile shows it on"
    );
    assert_eq!(hub.model.view.peek().page, None);
}

#[test]
fn the_card_keeps_clear_of_the_dock_the_dock_reports_also_while_it_is_open() {
    let (mut rig, plugin, _hub) = setup(&one_output());
    plugin.open_on(OUTPUT, Some(Rect::new(1800.0, 0.0, 71.0, 32.0)));
    rig.turn();
    let popups = rig.shell.open_popups();
    let before = rig.shell.popup_rect(popups[0]).expect("a placed card");
    let foot = |rect: Rect| rect.y + rect.height;
    assert!(foot(before) <= 1080.0 - 104.0 - 8.0, "{before:?}");
    // A dock whose edge is 700 px up (`dockSafeInset` 700): the card's foot stays 8 over it, so the card is cut to what is left.
    plugin.follow_dock(&Edge {
        output: "DP-1".to_owned(),
        top: 700.0,
        visible: true,
    });
    rig.turn();
    let cut = rig.shell.popup_rect(popups[0]).expect("a placed card");
    assert_eq!((cut.y, foot(cut)), (40.0, 1080.0 - 700.0 - 8.0));
    // The dock goes: the card has its room back, as for a session with no dock report.
    plugin.follow_dock(&Edge::absent());
    rig.turn();
    let back = rig.shell.popup_rect(popups[0]).expect("a placed card");
    // The card's content is measured after it opens, so it is a few px taller than the estimate it opened with.
    assert_eq!(
        (back.x, back.y, back.width),
        (before.x, before.y, before.width)
    );
    assert!(
        back.height >= before.height && back.height > cut.height,
        "{back:?} {before:?} {cut:?}"
    );
    // A dock of the default size or a smaller one never gives the card less than the 104 px of the default dock.
    plugin.follow_dock(&Edge {
        output: "DP-1".to_owned(),
        top: 72.0,
        visible: true,
    });
    rig.turn();
    assert_eq!(rig.shell.popup_rect(popups[0]), Some(back));
    assert!(rig.warnings().is_empty(), "{:?}", rig.warnings());
}
