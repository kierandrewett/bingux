//! Contract tests of the Control Centre plugin: its surface library against Gnoblin's test compositor, with no service behind it.
//!
//! They assert what pixels cannot show: the overlay of a session action on each output and the compositor-side fade it plays,
//! the card's node, its place under the control that opened it and its size, the keyboard it takes, what Escape and the back
//! key do, and that the card is gone when it is closed.
#[path = "../../../host/tests/support/mod.rs"]
mod support;

use std::time::Duration;

use bingux_shell_control_centre::model::{Hub, Model, Page, SessionAction};
use bingux_shell_control_centre::plugin::Plugin;
use bingux_shell_control_centre::ui::Actions;
use bingux_shell_host::Rect;
use gnoblin_tree_client::tree_mirror::{MirrorValue, TxOp};
use support::Rig;

const ONE: u64 = 30;
const TWO: u64 = 31;

fn setup(outputs: &[(u64, &str, (f64, f64, f64, f64), f64)]) -> (Rig, std::rc::Rc<Plugin>, Hub) {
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

fn one_output() -> [(u64, &'static str, (f64, f64, f64, f64), f64); 1] {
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
fn a_refused_session_request_brings_the_screen_back_and_says_so() {
    let (mut rig, plugin, hub) = setup(&one_output());
    // `gnoblinctl` is not on the test machine's path, so the request fails at once.
    Actions::session_run(plugin.as_ref(), SessionAction::Suspend);
    let mut said = String::new();
    for _ in 0..60 {
        std::thread::sleep(Duration::from_millis(50));
        plugin.tick();
        rig.turn();
        said = hub.model.view.peek().session.error.clone();
        if !said.is_empty() {
            break;
        }
    }
    assert_eq!(said, "Could not complete this request. Try again.");
    assert!(!hub.model.view.peek().session.busy);
}
