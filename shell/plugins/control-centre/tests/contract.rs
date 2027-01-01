//! Contract tests of the Control Centre plugin: its surface library against Gnoblin's test compositor, with no service behind it.
//!
//! They assert what pixels cannot show: the overlay of a session action on each output and the compositor-side fade it plays,
//! the card's node, its place under the control that opened it and its size, the keyboard it takes, what Escape and the back
//! key do, and that the card is gone when it is closed.
#[path = "../../../host/tests/support/mod.rs"]
mod support;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_shell_control_centre::bsm::Event;
use bingux_shell_control_centre::model::{Hub, Manager, Model, Page, SessionAction};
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
        // The black is the compositor's fill over a one pixel picture, not a picture of the output's size.
        let Some(MirrorValue::Effects(list)) = rig.comp.value(node.0, "effects") else {
            panic!("{output}: no effects on the overlay");
        };
        assert_eq!(
            list.iter()
                .map(|fx| (fx.kind.as_str(), fx.colour.as_str()))
                .collect::<Vec<_>>(),
            [("background", "#000000ff")],
            "{output}: filled black"
        );
        let Some(MirrorValue::Bytes(bytes)) = rig.comp.value(node.0, "pixels") else {
            panic!("{output}: no picture");
        };
        // The picture's header: the magic, then its width and height in pixels.
        let word = |at: usize| {
            u32::from_le_bytes(bytes[at * 4..at * 4 + 4].try_into().expect("four bytes"))
        };
        assert_eq!((word(1), word(2)), (1, 1), "{output}: one pixel, stretched");
        assert_eq!(
            rig.comp.value(node.0, "input"),
            Some(MirrorValue::Bool(false)),
            "{output}: takes no input"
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
        sets(node.0, "scale", false),
        [(MirrorValue::List(vec![0.9, 0.9, 1.0]), None)],
        "it starts at 0.9 of its size"
    );
    assert_eq!(
        sets(node.0, "scale", true),
        [(MirrorValue::List(vec![1.0, 1.0, 1.0]), Some(0.16))],
        "and grows to full size over 160 ms"
    );
    // The card is scaled about its own top edge: pivot_y 0 is that edge, pivot_x 0.5 its middle, so nothing else has to move for
    // the edge to stay where it is.
    let rect = rig.shell.popup_rect(popups[0]).expect("a placed card");
    assert_eq!(rig.comp.number(node.0, "pivot_y"), 0.0, "the top edge");
    assert_eq!(rig.comp.number(node.0, "pivot_x"), 0.5, "its middle");
    assert_eq!(rig.comp.number(node.0, "y"), rect.y, "where the card is");
    assert!(
        sets(node.0, "y", true).is_empty() && sets(node.0, "y", false).len() <= 1,
        "the card is placed once and never lifted: {:?}",
        sets(node.0, "y", false)
    );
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
    let timed = rig
        .comp
        .ops()
        .into_iter()
        .any(|op| matches!(op, TxOp::Set { node: n, seconds: Some(_), .. } if n == node.0));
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

/// A stand-in for the compositor's session verbs: it records the methods asked and, when `answer` says so, answers each at once
/// (`Some(true)` accepts, `Some(false)` refuses); with `None` the request stays unanswered, as one that the session is still
/// carrying out.
fn fake_session(plugin: &Plugin, answer: Option<bool>) -> Rc<RefCell<Vec<&'static str>>> {
    let asked = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&asked);
    plugin.use_session_call(Rc::new(
        move |method: &'static str, answered: Box<dyn FnOnce(bool)>| {
            seen.borrow_mut().push(method);
            if let Some(ok) = answer {
                answered(ok);
            }
            true
        },
    ));
    asked
}

/// Looks at the session action's clock every 50 ms, as the plugin's own timer does, until `done` holds or three seconds pass.
fn run_clock(rig: &mut Rig, plugin: &Rc<Plugin>, mut done: impl FnMut() -> bool) -> bool {
    for _ in 0..60 {
        std::thread::sleep(Duration::from_millis(50));
        // No host runs the plugin's timers here: the test does.
        plugin.advance_session(Instant::now());
        plugin.deliver();
        rig.turn();
        if done() {
            return true;
        }
    }
    false
}

#[test]
fn each_session_action_calls_its_method_of_the_compositors_session_once_the_screen_is_black() {
    for (action, method) in [
        (SessionAction::Suspend, "suspend"),
        (SessionAction::Logout, "logout"),
        (SessionAction::Reboot, "reboot"),
        (SessionAction::Poweroff, "poweroff"),
    ] {
        let (mut rig, plugin, _hub) = setup(&one_output());
        let asked = fake_session(&plugin, None);
        Actions::session_run(plugin.as_ref(), action);
        plugin.advance_session(Instant::now());
        assert!(
            asked.borrow().is_empty(),
            "{action:?} asks for nothing before the screen has faded to black"
        );
        let seen = Rc::clone(&asked);
        assert!(
            run_clock(&mut rig, &plugin, move || !seen.borrow().is_empty()),
            "{action:?} never asked"
        );
        assert_eq!(*asked.borrow(), [method], "{action:?} asks for {method}");
        // It is asked once, not at every look at the clock.
        plugin.advance_session(Instant::now());
        assert_eq!(asked.borrow().len(), 1);
    }
}

#[test]
fn an_accepted_session_request_keeps_the_screen_black_until_the_session_ends() {
    let (mut rig, plugin, hub) = setup(&one_output());
    let asked = fake_session(&plugin, Some(true));
    Actions::session_run(plugin.as_ref(), SessionAction::Reboot);
    let seen = Rc::clone(&asked);
    assert!(run_clock(&mut rig, &plugin, move || !seen
        .borrow()
        .is_empty()));
    plugin.deliver();
    rig.turn();
    let view = hub.model.view.peek();
    assert!(view.session.busy, "the card waits for the session to end");
    assert!(view.session.error.is_empty());
}

#[test]
fn a_refused_session_request_brings_the_screen_back_and_says_so() {
    let (mut rig, plugin, hub) = setup(&one_output());
    let asked = fake_session(&plugin, Some(false));
    Actions::session_run(plugin.as_ref(), SessionAction::Suspend);
    let seen = hub.clone();
    assert!(run_clock(&mut rig, &plugin, move || {
        !seen.model.view.peek().session.error.is_empty()
    }));
    assert_eq!(*asked.borrow(), ["suspend"]);
    let view = hub.model.view.peek();
    assert_eq!(
        view.session.error,
        "Could not complete this request. Try again."
    );
    assert!(!view.session.busy);
}

#[test]
fn a_request_that_cannot_go_out_brings_the_screen_back_and_says_so() {
    // No host runs this plugin, so there is no compositor to ask.
    let (mut rig, plugin, hub) = setup(&one_output());
    Actions::session_run(plugin.as_ref(), SessionAction::Suspend);
    let seen = hub.clone();
    assert!(run_clock(&mut rig, &plugin, move || {
        !seen.model.view.peek().session.error.is_empty()
    }));
    assert_eq!(
        hub.model.view.peek().session.error,
        "Could not complete this request. Try again."
    );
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
    // The dock goes: the card has its room back, as in the QML with `desktop.dock` off (`max(104, 96)`, `shell.qml:541`).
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

/// A stand-in for `bsmctl`: it writes each command line to `calls` beside it and answers what the test says. `request` is its
/// answer to a request (a JSON line, with the exit status of `status`), `events` what `monitor` prints before it waits.
///
/// A child process writes the script, not this one. Tests run on threads of one process, and a thread that forks while this
/// process still holds the script open for writing gives its child a copy of that descriptor: running the script then fails with
/// "text file busy" until the child has called exec.
fn stand_in_bsmctl(request: &str, status: u8, events: &str) -> (tempfile::TempDir, String) {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let directory = tempfile::tempdir().expect("a directory");
    let program = directory.path().join("bsmctl");
    let script = format!(
        "#!/bin/sh\necho \"$@\" >> \"$(dirname \"$0\")/calls\"\n\
         if [ \"$1\" = monitor ]; then\ncat <<'EVENTS'\n{events}\nEVENTS\nsleep 3\nexit 0\nfi\n\
         cat <<'ANSWER'\n{request}\nANSWER\nexit {status}\n"
    );
    let mut writer = Command::new("sh")
        .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(&program)
        .stdin(Stdio::piped())
        .spawn()
        .expect("sh");
    writer
        .stdin
        .take()
        .expect("its input")
        .write_all(script.as_bytes())
        .expect("the script");
    assert!(
        writer.wait().expect("sh ends").success(),
        "the script was written"
    );
    let path = program.to_str().expect("a path").to_owned();
    (directory, path)
}

fn calls(directory: &tempfile::TempDir) -> Vec<String> {
    std::fs::read_to_string(directory.path().join("calls"))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn hosted_view(hub: &Hub) -> (Manager, bool, String) {
    let view = hub.model.view.peek();
    (
        view.session.manager,
        view.session.busy,
        view.session.error.clone(),
    )
}

#[test]
fn a_hosted_session_asks_the_session_manager_and_draws_no_fade_of_its_own() {
    let (mut rig, plugin, hub) = setup(&one_output());
    let (directory, program) = stand_in_bsmctl("{\"operation_id\": 4}", 0, "");
    plugin.use_bsm(true, &program);
    assert_eq!(
        hosted_view(&hub).0,
        Manager::Hosted { phase: "" },
        "no request is open: no label"
    );
    Actions::session_choose(plugin.as_ref(), Some(SessionAction::SwitchUser));
    Actions::session_run(plugin.as_ref(), SessionAction::SwitchUser);
    assert!(
        hosted_view(&hub).1,
        "the page is busy from the moment the request is made"
    );
    assert!(deliver_until(&plugin, || !calls(&directory).is_empty()
        && hosted_view(&hub).1));
    assert_eq!(calls(&directory), ["switch-user --json"]);
    rig.turn();
    let node = rig.node("bingux-session-fade DP-1");
    assert!(
        !rig.comp.ops().into_iter().any(|op| matches!(
            op,
            TxOp::Set { node: n, ref key, seconds: Some(_), .. } if n == node.0 && key == "opacity"
        )),
        "the session manager composes the fade; the card plays none"
    );
    // An accepted request is not a success: the page is busy until the monitor says how it ended.
    assert!(hosted_view(&hub).1);
    // The event can come before `bsmctl`'s answer has been read; the client keeps it and applies it when the answer names
    // operation 4, so the label shows once both are in.
    plugin.bsm_event(&Event::Transition {
        id: "4".to_owned(),
        phase: "authorising".to_owned(),
        reason: String::new(),
    });
    assert!(
        deliver_until(&plugin, || hosted_view(&hub).0
            == Manager::Hosted {
                phase: "Checking permission"
            }),
        "the label follows the manager's phase: {:?}",
        hosted_view(&hub).0
    );
    plugin.bsm_event(&Event::Finished {
        id: "4".to_owned(),
        success: true,
        reason: String::new(),
    });
    let (_, busy, error) = hosted_view(&hub);
    assert!(!busy && error.is_empty());
    assert_eq!(
        hub.model.view.peek().session.pending,
        None,
        "the question is closed"
    );
}

#[test]
fn a_hosted_request_that_is_refused_or_fails_shows_the_managers_reason() {
    let (_rig, plugin, hub) = setup(&one_output());
    let (directory, program) = stand_in_bsmctl(
        "{\"error\":{\"code\":\"inhibited\",\"message\":\"x\"}}",
        1,
        "",
    );
    plugin.use_bsm(true, &program);
    Actions::session_choose(plugin.as_ref(), Some(SessionAction::Reboot));
    Actions::session_run(plugin.as_ref(), SessionAction::Reboot);
    assert!(deliver_until(&plugin, || !hosted_view(&hub).1));
    assert_eq!(calls(&directory), ["reboot --json"]);
    assert_eq!(
        hosted_view(&hub).2,
        "Another application is blocking this. Close it and try again. (inhibited)"
    );
    assert_eq!(hub.model.view.peek().session.pending, None);
}

#[test]
fn a_hosted_session_without_bsmctl_says_the_manager_is_unavailable() {
    let (_rig, plugin, hub) = setup(&one_output());
    plugin.use_bsm(true, "/nonexistent/bsmctl");
    Actions::session_run(plugin.as_ref(), SessionAction::Suspend);
    assert!(deliver_until(&plugin, || !hosted_view(&hub).1));
    assert_eq!(
        hosted_view(&hub).2,
        "The session manager is not available. (unavailable)"
    );
}

#[test]
fn the_list_stays_pressable_and_cancel_works_while_a_hosted_request_runs() {
    let (_rig, plugin, hub) = setup(&one_output());
    let (_directory, program) = stand_in_bsmctl("{\"operation_id\": 8}", 0, "");
    plugin.use_bsm(true, &program);
    Actions::session_choose(plugin.as_ref(), Some(SessionAction::Logout));
    Actions::session_run(plugin.as_ref(), SessionAction::Logout);
    assert!(hosted_view(&hub).1);
    Actions::session_choose(plugin.as_ref(), None);
    assert_eq!(
        hub.model.view.peek().session.pending,
        None,
        "Cancel closes the question"
    );
    Actions::session_choose(plugin.as_ref(), Some(SessionAction::Suspend));
    assert_eq!(
        hub.model.view.peek().session.pending,
        Some(SessionAction::Suspend)
    );
    // Only the action itself waits for the request that is open.
    Actions::session_run(plugin.as_ref(), SessionAction::Suspend);
    plugin.retire();
}

#[test]
fn the_lock_button_of_a_hosted_session_asks_the_session_manager_and_closes_the_card() {
    let (mut rig, plugin, hub) = setup(&one_output());
    let (directory, program) = stand_in_bsmctl("{\"operation_id\": 2}", 0, "");
    plugin.use_bsm(true, &program);
    plugin.open_on(OUTPUT, None);
    rig.turn();
    Actions::lock(plugin.as_ref());
    assert!(deliver_until(&plugin, || !calls(&directory).is_empty()));
    assert_eq!(calls(&directory), ["lock --json"]);
    assert!(!plugin.is_open(), "the card closes");
    assert!(hosted_view(&hub).1, "the lock is followed like any request");
}

#[test]
fn the_monitor_is_followed_for_the_life_of_the_plugin_and_a_lost_one_fails_an_open_request() {
    let (_rig, plugin, hub) = setup(&one_output());
    let events = "{\"event\":\"transition\",\"operation_id\":6,\"phase\":\"animating\"}";
    let (directory, program) = stand_in_bsmctl("{\"operation_id\": 6}", 0, events);
    plugin.use_bsm(true, &program);
    plugin.start_monitor();
    Actions::session_choose(plugin.as_ref(), Some(SessionAction::Poweroff));
    Actions::session_run(plugin.as_ref(), SessionAction::Poweroff);
    assert!(
        deliver_until(&plugin, || {
            hosted_view(&hub).0 == Manager::Hosted { phase: "Working" }
        }),
        "the monitor's event reached the page"
    );
    assert!(calls(&directory).contains(&"monitor --json".to_owned()));
    // The stand-in's monitor ends after three seconds: the request that is still open fails, as `bsmctl` is lost.
    assert!(deliver_until(&plugin, || !hosted_view(&hub).1));
    assert_eq!(
        hosted_view(&hub).2,
        "Lost contact with the session manager. The request may still complete. (monitor_lost)"
    );
    plugin.retire();
}

#[test]
fn a_session_without_the_session_manager_is_not_hosted() {
    let (_rig, plugin, hub) = setup(&one_output());
    assert_eq!(hosted_view(&hub).0, Manager::Standalone);
    assert_eq!(SessionAction::ALL.len(), 4, "no Switch User");
    plugin.start_monitor();
    assert_eq!(hosted_view(&hub).0, Manager::Standalone);
}
